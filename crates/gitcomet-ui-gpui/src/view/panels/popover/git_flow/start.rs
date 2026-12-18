//! The Start dialog: the branch type, its name and start point, what stops
//! it, and the steps it will take, rendered from the plan that runs.

use super::super::host::single_line_input;
use super::super::{
    ConfirmDialog, DIALOG_540_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button, hotkey_hint,
    input_label,
};
use super::availability::flow_config;
use super::dialog_parts::{
    CHECKING, Steps, fetch_running, fetch_slot, field, note, published_branches,
    reserved_steps_section,
};
use super::preflight::Review;
use super::type_pills::type_pills;
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _, TextInput};
use crate::view::{GitFlowPopoverKind, PopoverKind, RepoPopoverKind};
use gitcomet_core::git_flow::config::{FlowConfig, TopicType};
use gitcomet_core::git_flow::defaults::FlowDefaults;
use gitcomet_core::git_flow::facts::FlowFacts;
use gitcomet_core::git_flow::next_action::type_label;
use gitcomet_core::git_flow::plan::{
    FlowBlocker, FlowFetch, FlowPlan, PlanResult, START_MAX_STEPS, StartOptions, open_branches,
    stale_start_branch, start_fetch, start_plan,
};
use gitcomet_core::services::CheckoutRemoteBranchMode;
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Entity, FocusHandle, SharedString, Subscription, Window, div};

/// The steps' note until a name is typed.
const NAME_FIRST: &str = "Type a name to see the steps.";
/// The steps' note while something above stops the start.
const STOPPED: &str = "The steps show once nothing above stops the start.";

/// The plan Start runs: the previewed plan, once the dialog's fetch is over.
/// The button and Enter both go by it.
fn runnable(repo: &RepoState, config: &FlowConfig, options: &StartOptions) -> Option<FlowPlan> {
    if fetch_running(repo) {
        return None;
    }
    match start_status(repo, config, options) {
        StartStatus::Planned { plan: Ok(plan), .. } => Some(plan),
        StartStatus::Planned { plan: Err(_), .. }
        | StartStatus::Checking
        | StartStatus::Unreadable(_) => None,
    }
}

/// What the steps block shows for the options typed so far.
fn start_steps<'a>(status: &'a StartStatus<'_>) -> Steps<'a> {
    match status {
        StartStatus::Checking => Steps::Note(CHECKING),
        StartStatus::Planned { plan: Ok(plan), .. } => Steps::Plan(plan),
        StartStatus::Planned {
            plan: Err(blockers),
            ..
        } if blockers.contains(&FlowBlocker::EmptyName) => Steps::Note(NAME_FIRST),
        StartStatus::Planned { plan: Err(_), .. } | StartStatus::Unreadable(_) => {
            Steps::Note(STOPPED)
        }
    }
}

pub(in crate::view) struct StartForm {
    pub(in crate::view::panels::popover) repo_id: RepoId,
    pub(in crate::view::panels::popover) type_id: String,
    pub(in crate::view::panels::popover) name: Entity<TextInput>,
    pub(in crate::view::panels::popover) start_point: Entity<TextInput>,
    pub(in crate::view::panels::popover) fast_forward: bool,
    fast_forward_focus: FocusHandle,
    pub(in crate::view::panels::popover) allow_another: bool,
    allow_another_focus: FocusHandle,
    /// Start the branch in a new worktree; opens as the type's `worktree` key.
    pub(in crate::view::panels::popover) worktree: bool,
    pub(in crate::view::panels::popover) worktree_focus: FocusHandle,
    /// The version was offered for this type, so typed text is never replaced.
    version_offered: bool,
    fetch: Option<FlowFetch>,
    _subscriptions: [Subscription; 2],
}

fn start_refresh(
    repo: &RepoState,
    config: &FlowConfig,
    options: &StartOptions,
    previous: Option<&FlowFetch>,
) -> Option<FlowFetch> {
    if config.bool_option(&options.type_id, "start", "fetch") == Some(false) {
        return None;
    }
    let published = published_branches(repo, config);
    let input = options.start_point.trim();
    let local = input.strip_prefix("refs/heads/").unwrap_or(input);
    let branch = if repo
        .branches
        .ready()
        .is_some_and(|branches| branches.iter().any(|branch| branch.name == local))
    {
        Some(local)
    } else {
        input
            .strip_prefix("refs/remotes/")
            .unwrap_or(input)
            .strip_prefix(&config.remote)
            .and_then(|name| name.strip_prefix('/'))
            .filter(|name| published.contains(name))
    };
    if previous.is_some_and(|fetch| {
        fetch.remote == config.remote && branch.is_none_or(|name| fetch.covers(name))
    }) {
        return None;
    }
    let mut fetch = start_fetch(config, Some(&published))?;
    if let Some(name) = branch {
        fetch.include_branch(name, &published);
    }
    Some(fetch)
}

impl StartForm {
    pub(in crate::view) fn options(&self, cx: &App) -> StartOptions {
        StartOptions {
            type_id: self.type_id.clone(),
            name: self.name.read(cx).text().to_owned(),
            start_point: self.start_point.read(cx).text().trim().to_owned(),
            fast_forward: self.fast_forward,
            allow_another: self.allow_another,
            worktree: self.worktree,
        }
    }
}

/// What the dialog can say about the options typed so far.
#[derive(Debug, Eq, PartialEq)]
pub(in crate::view) enum StartStatus<'a> {
    /// The facts for these options have not arrived yet.
    Checking,
    Unreadable(&'a str),
    Planned {
        facts: &'a FlowFacts,
        plan: PlanResult,
    },
}

pub(in crate::view) fn start_status<'a>(
    repo: &'a RepoState,
    config: &FlowConfig,
    options: &StartOptions,
) -> StartStatus<'a> {
    let Some(asked) = repo.git_flow_facts.as_ref() else {
        return StartStatus::Checking;
    };
    if asked.request != options.dialog_facts_request() {
        return StartStatus::Checking;
    }
    match &asked.facts {
        Loadable::Ready(facts) => StartStatus::Planned {
            facts,
            plan: start_plan(config, facts, options),
        },
        Loadable::Error(message) => StartStatus::Unreadable(message),
        Loadable::Loading | Loadable::NotLoaded => StartStatus::Checking,
    }
}

/// The name names a branch or tag that cannot be created.
fn name_refused(status: &StartStatus<'_>) -> bool {
    let StartStatus::Planned {
        plan: Err(blockers),
        ..
    } = status
    else {
        return false;
    };
    blockers.iter().any(|blocker| {
        matches!(
            blocker,
            FlowBlocker::InvalidName { .. }
                | FlowBlocker::BranchExists { .. }
                | FlowBlocker::RemoteBranchExists { .. }
                | FlowBlocker::TagExists { .. }
        )
    })
}

fn topic<'a>(config: &'a FlowConfig, type_id: &str) -> Option<&'a TopicType> {
    config.topics.iter().find(|topic| topic.id == type_id)
}

/// The box opens as the type's `worktree` key.
fn worktree_default(config: &FlowConfig, type_id: &str) -> bool {
    topic(config, type_id).is_some_and(|topic| topic.worktree)
}

impl PopoverHost {
    fn git_flow_start_repo(&self) -> Option<(&StartForm, &RepoState, &FlowConfig)> {
        let form = self.git_flow.start.as_ref()?;
        let repo = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == form.repo_id)?;
        Some((form, repo, flow_config(repo)?))
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_start(
        &mut self,
        repo_id: RepoId,
        type_id: String,
        start_point: String,
        name: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let name_input = single_line_input("name", window, cx);
        name_input.update(cx, |input, cx| input.set_text(name, cx));
        let start_input = single_line_input("branch, tag or commit", window, cx);
        start_input.update(cx, |input, cx| input.set_text(start_point, cx));
        let name_subscription = cx.observe_in(&name_input, window, |this, input, window, cx| {
            if input.update(cx, |input, _| input.take_enter_pressed()) {
                this.submit_git_flow_start(window, cx);
                return;
            }
            this.mark_git_flow_start_name(cx);
            cx.notify();
        });
        let start_subscription = cx.observe_in(&start_input, window, |this, input, window, cx| {
            if input.update(cx, |input, _| input.take_enter_pressed()) {
                this.submit_git_flow_start(window, cx);
                return;
            }
            this.request_git_flow_start_facts(false, cx);
            this.mark_git_flow_start_name(cx);
            cx.notify();
        });
        window.focus(&name_input.read(cx).focus_handle(), cx);
        let worktree = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(flow_config)
            .is_some_and(|config| worktree_default(config, &type_id));
        self.git_flow.start = Some(StartForm {
            repo_id,
            type_id,
            name: name_input,
            start_point: start_input,
            fast_forward: true,
            fast_forward_focus: focus_order::field(cx),
            allow_another: false,
            allow_another_focus: focus_order::field(cx),
            worktree,
            worktree_focus: focus_order::field(cx),
            version_offered: false,
            fetch: None,
            _subscriptions: [name_subscription, start_subscription],
        });
        self.request_git_flow_start_facts(true, cx);
        self.sync_git_flow_start(cx);
    }

    fn request_git_flow_start_facts(&mut self, opening: bool, cx: &App) {
        let Some((form, repo, config)) = self.git_flow_start_repo() else {
            return;
        };
        let repo_id = form.repo_id;
        let options = form.options(cx);
        let request = options.dialog_facts_request();
        let fetch = start_refresh(repo, config, &options, form.fetch.as_ref());
        let message = if opening || fetch.is_some() {
            if let Some(form) = &mut self.git_flow.start {
                form.fetch = fetch.clone();
            }
            GitFlowMsg::LoadFacts {
                repo_id,
                request,
                fetch,
            }
        } else {
            GitFlowMsg::ChangeStartPoint { repo_id, request }
        };
        self.store.dispatch(Msg::GitFlow(message));
    }

    fn mark_git_flow_start_name(&self, cx: &mut App) {
        let Some((form, repo, config)) = self.git_flow_start_repo() else {
            return;
        };
        let refused = name_refused(&start_status(repo, config, &form.options(cx)));
        let name = form.name.clone();
        name.update(cx, |input, cx| input.set_invalid(refused, cx));
    }

    /// After new state: offer the next version once the facts arrive, and
    /// mark the name against them.
    pub(in crate::view::panels::popover) fn sync_git_flow_start(&mut self, cx: &mut App) {
        let start_open = matches!(
            &self.popover,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::GitFlow(GitFlowPopoverKind::Start { .. }),
                ..
            })
        );
        if !start_open {
            return;
        }
        let suggestion = self.git_flow_start_repo().and_then(|(form, repo, config)| {
            if form.version_offered
                || repo.git_flow_facts_rev == self.git_flow.opened_revision
                || fetch_running(repo)
            {
                return None;
            }
            let StartStatus::Planned { facts, .. } = start_status(repo, config, &form.options(cx))
            else {
                return None;
            };
            match &facts.defaults {
                Some(FlowDefaults::StartVersion(version)) => Some(version.clone()),
                _ => Some(None),
            }
        });
        if let (Some(suggestion), Some(form)) = (suggestion, self.git_flow.start.as_mut()) {
            form.version_offered = true;
            let name = form.name.clone();
            if let Some(version) = suggestion
                && name.read(cx).text().is_empty()
            {
                name.update(cx, |input, cx| input.set_text(version, cx));
            }
        }
        self.mark_git_flow_start_name(cx);
    }

    pub(in crate::view::panels::popover) fn select_git_flow_start_type(
        &mut self,
        type_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((start_point, worktree)) =
            self.git_flow_start_repo().and_then(|(_, _, config)| {
                let start_point = topic(config, &type_id)?.start_point.clone();
                Some((start_point, worktree_default(config, &type_id)))
            })
        else {
            return;
        };
        let Some(form) = self.git_flow.start.as_mut() else {
            return;
        };
        form.type_id = type_id;
        form.version_offered = false;
        form.allow_another = false;
        form.worktree = worktree;
        let start = form.start_point.clone();
        start.update(cx, |input, cx| input.set_text(start_point, cx));
        self.request_git_flow_start_facts(false, cx);
        self.sync_git_flow_start(cx);
        cx.notify();
    }

    pub(in crate::view::panels::popover) fn submit_git_flow_start(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((form, repo, config)) = self.git_flow_start_repo() else {
            return;
        };
        let options = form.options(cx);
        let Some(plan) = runnable(repo, config, &options) else {
            return;
        };
        self.submit_git_flow_plan(
            GitFlowMsg::Start {
                repo_id: form.repo_id,
                options,
                plan,
            },
            window,
            cx,
        );
    }

    fn check_out_remote_git_flow_branch(
        &mut self,
        remote: String,
        branch: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo_id) = self.git_flow.start.as_ref().map(|form| form.repo_id) else {
            return;
        };
        self.store.dispatch(Msg::CheckoutRemoteBranch {
            repo_id,
            remote,
            local_branch: branch.clone(),
            branch,
            mode: CheckoutRemoteBranchMode::Create,
        });
        self.close_popover_and_restore_focus(window, cx);
    }
}

/// The boxes the facts call for: fast-forwarding a stale start branch, and
/// starting another branch of a tagged type that has one open.
fn planned_checks(
    form: &StartForm,
    config: &FlowConfig,
    options: &StartOptions,
    facts: &FlowFacts,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let mut sections = Vec::new();
    if let Some(branch) = stale_start_branch(facts, &options.start_point) {
        sections.push(form_box(
            "git_flow_start_fast_forward",
            format!("Fast-forward {} first", branch.name),
            form.fast_forward,
            &form.fast_forward_focus,
            |form| &mut form.fast_forward,
            theme,
            cx,
        ));
    }
    let open = topic(config, &options.type_id)
        .map(|topic| open_branches(config, topic, facts))
        .unwrap_or_default();
    if open.is_empty() {
        return sections;
    }
    let label = type_label(&options.type_id).to_lowercase();
    sections.push(
        note(
            theme,
            theme.colors.foreground.secondary,
            format!("{} is still open.", open.join(", ")),
        )
        .into_any_element(),
    );
    sections.push(form_box(
        "git_flow_start_allow_another",
        format!("Start another {label}"),
        form.allow_another,
        &form.allow_another_focus,
        |form| &mut form.allow_another,
        theme,
        cx,
    ));
    sections
}

/// A box that flips one of the form's choices; `id` is also its debug
/// selector.
fn form_box(
    id: &'static str,
    label: impl Into<SharedString>,
    checked: bool,
    focus: &FocusHandle,
    choice: fn(&mut StartForm) -> &mut bool,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::AnyElement {
    checkbox_row(id, id, label, checked, focus, theme, cx)
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                if let Some(form) = this.git_flow.start.as_mut() {
                    let value = choice(form);
                    *value = !*value;
                }
                cx.notify();
            }),
        )
        .into_any_element()
}

/// The branch exists only on the remote: offer to check that one out.
fn remote_offer(
    text: String,
    remote: String,
    branch: String,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    div()
        .px_2()
        .py_0p5()
        .flex()
        .items_center()
        .gap_2()
        .child(note(theme, theme.colors.foreground.secondary, text))
        .child(
            components::Button::new(
                "git_flow_start_check_out_remote",
                format!("Check out {remote}/{branch}"),
            )
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.check_out_remote_git_flow_branch(remote.clone(), branch.clone(), window, cx);
            }),
        )
}

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some((form, repo, config)) = this.git_flow_start_repo() else {
        return div();
    };
    let options = form.options(cx);
    let status = start_status(repo, config, &options);
    let label = type_label(&options.type_id).to_lowercase();
    let mut dialog = ConfirmDialog::new(format!("Start {label}"), DIALOG_540_WIDTH)
        .section(div().px_2().py_1().flex().child(type_pills(
            "git_flow_start_type",
            config,
            Some(&options.type_id),
            false,
            theme,
            cx,
            |this, type_id, _window, cx| this.select_git_flow_start_type(type_id, cx),
        )))
        // Create branch asks for its source first, so a name handed over
        // from there stays in the second field.
        .section(input_label(theme, "Start point"))
        .section(field(&form.start_point))
        .section(input_label(theme, "Name"))
        .section(field(&form.name));
    dialog = dialog.section(form_box(
        "git_flow_start_worktree",
        "Start in a new worktree",
        form.worktree,
        &form.worktree_focus,
        |form| &mut form.worktree,
        theme,
        cx,
    ));

    let mut blockers = Vec::new();
    let review = Review::for_plan(this, repo, runnable(repo, config, &options).as_ref());
    match &status {
        StartStatus::Checking => {}
        StartStatus::Unreadable(message) => blockers.push((*message).to_owned()),
        StartStatus::Planned { facts, plan } => {
            let checks = planned_checks(form, config, &options, facts, theme, cx);
            for section in checks {
                dialog = dialog.section(section);
            }
            if let Err(found) = plan {
                for blocker in found {
                    match blocker {
                        FlowBlocker::EmptyName | FlowBlocker::AnotherOpen { .. } => {}
                        FlowBlocker::RemoteBranchExists { remote, branch } => {
                            dialog = dialog.section(remote_offer(
                                blocker.to_string(),
                                remote.clone(),
                                branch.clone(),
                                theme,
                                cx,
                            ));
                        }
                        other => blockers.push(other.to_string()),
                    }
                }
            }
        }
    }
    for blocker in blockers {
        dialog = dialog.section(note(theme, theme.colors.status.danger.foreground, blocker));
    }
    dialog = dialog
        .divider(theme)
        .section(fetch_slot(repo, config, &review, theme))
        .section(reserved_steps_section(
            "git_flow_start_steps",
            start_steps(&status),
            START_MAX_STEPS,
            theme,
        ));
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_start_cancel",
            "git_flow_start_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_start_submit", review.label("Start"))
            .separated_end_slot(hotkey_hint(theme, "git_flow_start_submit_hint", "Enter"))
            .style(components::ButtonStyle::Filled)
            .disabled_reason(
                options
                    .name
                    .trim()
                    .is_empty()
                    .then_some(NAME_FIRST)
                    .or(review.disabled_reason()),
            )
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_start(window, cx);
            }),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::{StartStatus, name_refused, start_status};
    use gitcomet_core::domain::{CommitId, RepoSpec};
    use gitcomet_core::git_flow::defaults::DefaultsRequest;
    use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts, LocalBranch};
    use gitcomet_core::git_flow::plan::{FlowBlocker, StartOptions};
    use gitcomet_core::git_flow::settings::FlowPreset;
    use gitcomet_state::model::{FlowFetchState, GitFlowFacts, Loadable, RepoId, RepoState};
    use std::sync::Arc;

    fn facts(branches: &[&str]) -> FlowFacts {
        FlowFacts {
            head: Some("develop".to_owned()),
            branches: branches
                .iter()
                .map(|name| LocalBranch {
                    name: (*name).to_owned(),
                    tip: CommitId("b".repeat(40).into()),
                    remote: None,
                })
                .collect(),
            remote_branches: None,
            tags: Vec::new(),
            worktrees: Vec::new(),
            main_worktree: "/repo".into(),
            home: None,
            revisions: vec![("develop".to_owned(), Some(CommitId("b".repeat(40).into())))],
            topic: None,
            worktree: None,
            defaults: None,
        }
    }

    fn repo(asked: Option<(&str, Loadable<Arc<FlowFacts>>)>) -> RepoState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "/tmp/repo".into(),
            },
        );
        repo.git_flow_facts = asked.map(|(start_point, facts)| GitFlowFacts {
            request: FactsRequest {
                revisions: vec![start_point.to_owned()],
                working_tree: true,
                defaults: Some(DefaultsRequest::StartVersion {
                    type_id: "feature".to_owned(),
                }),
                ..FactsRequest::default()
            },
            fetch: FlowFetchState::Skipped,
            facts,
        });
        repo
    }

    fn options(name: &str) -> StartOptions {
        let config = FlowPreset::Classic.config("main");
        StartOptions::new(&config.topics[0], name)
    }

    #[test]
    fn the_status_waits_for_the_facts_of_the_typed_start_point() {
        let config = FlowPreset::Classic.config("main");
        let ready = Loadable::Ready(Arc::new(facts(&["develop"])));
        assert_eq!(
            start_status(&repo(None), &config, &options("x")),
            StartStatus::Checking
        );
        assert_eq!(
            start_status(&repo(Some(("main", ready.clone()))), &config, &options("x")),
            StartStatus::Checking,
            "facts for another start point"
        );
        assert_eq!(
            start_status(
                &repo(Some(("develop", Loadable::Loading))),
                &config,
                &options("x")
            ),
            StartStatus::Checking
        );
        assert!(matches!(
            start_status(&repo(Some(("develop", ready))), &config, &options("x")),
            StartStatus::Planned { plan: Ok(_), .. }
        ));
    }

    #[test]
    fn only_a_refused_name_marks_the_name_field() {
        let config = FlowPreset::Classic.config("main");
        let ready = Loadable::Ready(Arc::new(facts(&["develop", "feature/taken"])));
        let repo = repo(Some(("develop", ready)));
        let status = start_status(&repo, &config, &options("taken"));
        assert!(matches!(
            &status,
            StartStatus::Planned { plan: Err(blockers), .. }
                if blockers == &[FlowBlocker::BranchExists { branch: "feature/taken".to_owned() }]
        ));
        assert!(name_refused(&status));
        assert!(!name_refused(&start_status(&repo, &config, &options(""))));
        assert!(!name_refused(&start_status(
            &repo,
            &config,
            &options("free")
        )));
    }
}
