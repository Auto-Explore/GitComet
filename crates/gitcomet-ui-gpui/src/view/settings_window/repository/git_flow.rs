use super::{RepositorySettingsTarget, RepositoryWindow, WorkspaceSource};
use crate::theme::AppTheme;
use crate::view::panels::popover::git_flow::availability;
use crate::view::{GitCometView, GitFlowPopoverKind, PopoverKind, components};
use gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE;
use gitcomet_state::model::{AppState, LoadKind, Loadable, RepoLifetime};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::prelude::*;
use gpui::{SharedString, Stateful, div};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SettingsRevision {
    checkout: RepoLifetime,
    flow: u64,
    local: u64,
    remote: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Status {
    Closed,
    OpenWorkspace,
    Activate,
    Refresh(SharedString),
    Loading,
    Unavailable(SharedString),
    Setup(SettingsRevision),
    Configured(SettingsRevision),
}

impl Status {
    fn for_checkout(target: &RepositorySettingsTarget, state: &AppState) -> Self {
        let Some(repo) = state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == target.workdir)
        else {
            return Self::Closed;
        };
        if repo.is_provisional_external_drop_open() || repo.local_actions_in_flight > 0 {
            return Self::Loading;
        }
        match &repo.open {
            Loadable::NotLoaded => return Self::Activate,
            Loadable::Loading => return Self::Loading,
            Loadable::Error(error) => return Self::Unavailable(error.clone().into()),
            Loadable::Ready(()) => {}
        }
        if repo.repository_key() != target.key {
            return Self::Unavailable(
                "This checkout has changed. Reopen Repository Settings.".into(),
            );
        }
        if repo.is_bare() {
            return Self::Unavailable(WORKING_TREE_REQUIRED_MESSAGE.into());
        }
        if state.active_repo != Some(repo.id) || repo.is_backend_parked() {
            return Self::Activate;
        }
        if [
            LoadKind::GitFlow,
            LoadKind::Branches,
            LoadKind::RemoteBranches,
        ]
        .iter()
        .any(|kind| repo.loads_in_flight.is_in_flight(*kind))
        {
            return Self::Loading;
        }
        if let (Loadable::Error(reason), _, _)
        | (_, Loadable::Error(reason), _)
        | (_, _, Loadable::Error(reason)) =
            (&repo.git_flow, &repo.branches, &repo.remote_branches)
        {
            return Self::Refresh(reason.clone().into());
        }
        if repo.git_flow_needs_refresh
            || repo.git_flow.ready().is_none()
            || repo.branches.ready().is_none()
            || repo.remote_branches.ready().is_none()
        {
            return Self::Refresh("Refresh this checkout’s Git Flow settings and branches.".into());
        }
        let revision = SettingsRevision {
            checkout: repo.lifetime_id(),
            flow: repo.git_flow_rev,
            local: repo.branches_rev,
            remote: repo.remote_branches_rev,
        };
        if availability::flow_config(repo).is_some() {
            Self::Configured(revision)
        } else if availability::has_commits(repo) {
            Self::Setup(revision)
        } else {
            Self::Unavailable(availability::NO_COMMITS.into())
        }
    }

    fn detail(&self) -> SharedString {
        match self {
            Self::Closed => "Open this checkout to configure Git Flow.".into(),
            Self::OpenWorkspace => {
                "Open this workspace to configure Git Flow for this checkout.".into()
            }
            Self::Activate => "Switch to this checkout to load its Git Flow settings.".into(),
            Self::Loading => "Loading Git Flow settings…".into(),
            Self::Refresh(reason) | Self::Unavailable(reason) => reason.clone(),
            Self::Setup(_) => "Choose base branches and branch types for this repository.".into(),
            Self::Configured(_) => {
                "Manage base branches and branch types for this repository.".into()
            }
        }
    }

    fn action(&self) -> Option<&'static str> {
        match self {
            Self::Closed => Some("Open repository"),
            Self::OpenWorkspace => Some("Open workspace"),
            Self::Activate => Some("Activate repository"),
            Self::Refresh(_) => Some("Refresh"),
            Self::Setup(_) => Some("Set up…"),
            Self::Configured(_) => Some("Settings…"),
            Self::Loading | Self::Unavailable(_) => None,
        }
    }
}

struct Owner {
    window: gpui::WindowHandle<GitCometView>,
    dialog_open: bool,
    _model_subscription: gpui::Subscription,
    _dialog_subscription: gpui::Subscription,
}

pub(super) struct GitFlowSection {
    pub(super) source: Option<WorkspaceSource>,
    owner: Option<Owner>,
    status: Status,
}

impl GitFlowSection {
    pub(super) fn new(source: Option<WorkspaceSource>) -> Self {
        Self {
            source,
            owner: None,
            status: Status::Closed,
        }
    }
}

impl RepositoryWindow {
    pub(super) fn observe_git_flow(cx: &mut gpui::Context<Self>) {
        cx.observe_global::<crate::app::GitCometWindowRegistry>(Self::bind_git_flow)
            .detach();
        cx.observe_global::<crate::workspaces::WorkspaceManager>(|this, cx| {
            match &this.flow.owner {
                None => this.bind_git_flow(cx),
                Some(owner) if owner.dialog_open => cx.notify(),
                _ => {}
            }
        })
        .detach();
    }

    pub(super) fn bind_git_flow(&mut self, cx: &mut gpui::Context<Self>) {
        let workspace = self.flow.source.as_ref().map(|source| source.id);
        let owner = crate::app::repository_settings_owner(cx, &self.target.workdir, workspace);
        let Some((window, model, dialogs)) = owner.and_then(|window| {
            window
                .read_with(cx, |view, _| {
                    (window, view.ui_model.clone(), view.popover_host.clone())
                })
                .ok()
        }) else {
            self.flow.owner = None;
            let saved = self.flow.source.as_ref().is_some_and(|source| {
                !crate::workspaces::is_open_in_a_window(cx, source.id)
                    && crate::workspaces::with_workspace(cx, source.id, |workspace| {
                        workspace.repositories.contains(&source.path)
                    }) == Some(true)
            });
            self.set_git_flow_status(
                if saved {
                    Status::OpenWorkspace
                } else {
                    Status::Closed
                },
                cx,
            );
            return;
        };
        if self
            .flow
            .owner
            .as_ref()
            .is_none_or(|owner| owner.window.window_id() != window.window_id())
        {
            self.flow.owner = Some(Owner {
                window,
                dialog_open: dialogs.read(cx).is_open(),
                _dialog_subscription: cx.observe(&dialogs, |this, dialogs, cx| {
                    let open = dialogs.read(cx).is_open();
                    if let Some(owner) = &mut this.flow.owner
                        && owner.dialog_open != open
                    {
                        owner.dialog_open = open;
                        cx.notify();
                    }
                }),
                _model_subscription: cx.observe(&model, |this, model, cx| {
                    let status = Status::for_checkout(&this.target, &model.read(cx).state);
                    this.set_git_flow_status(status, cx);
                }),
            });
            cx.notify();
        }
        self.set_git_flow_status(
            Status::for_checkout(&self.target, &model.read(cx).state),
            cx,
        );
    }

    fn set_git_flow_status(&mut self, status: Status, cx: &mut gpui::Context<Self>) {
        if self.flow.status != status {
            self.flow.status = status;
            cx.notify();
        }
    }

    fn open_git_flow(&mut self, cx: &mut gpui::Context<Self>) {
        let status = self.flow.status.clone();
        self.bind_git_flow(cx);
        if self.flow.status != status {
            return;
        }
        let target = self.target.clone();
        let owner = self.flow.owner.as_ref().map(|owner| owner.window);
        let source = self.flow.source.clone();
        cx.defer(move |cx| {
            if status == Status::OpenWorkspace {
                if let Some(source) = source {
                    crate::app::open_workspace_from_settings(cx, source.id, source.path);
                }
                return;
            }
            if status == Status::Closed {
                crate::app::open_repository_from_settings(
                    cx,
                    target.workdir,
                    source.map(|source| source.id),
                );
                return;
            }
            let Some(owner) = owner else {
                return;
            };
            let _ = owner.update(cx, |view, window, cx| {
                window.activate();
                if view.blocks_repository_management_actions()
                    || view.popover_host.read(cx).is_open()
                    || status != Status::for_checkout(&target, &view.state)
                    || status != Status::for_checkout(&target, &view.store.snapshot())
                {
                    return;
                }
                let Some(repo) = view
                    .state
                    .repos
                    .iter()
                    .find(|repo| repo.spec.workdir == target.workdir)
                else {
                    return;
                };
                let repo_id = repo.id;
                let kind = match status {
                    Status::Activate | Status::Refresh(_) => {
                        let needs_open =
                            repo.is_backend_parked() || matches!(repo.open, Loadable::NotLoaded);
                        if needs_open && view.state.active_repo == Some(repo_id) {
                            view.store.dispatch(Msg::SetActiveRepo { repo_id });
                        } else {
                            view.activate_repo(repo_id, cx);
                        }
                        if !needs_open {
                            view.store
                                .dispatch(Msg::GitFlow(GitFlowMsg::RefreshSettings { repo_id }));
                        }
                        return;
                    }
                    Status::Setup(_) => GitFlowPopoverKind::Setup,
                    Status::Configured(_) => GitFlowPopoverKind::Settings,
                    Status::Closed
                    | Status::OpenWorkspace
                    | Status::Loading
                    | Status::Unavailable(_) => return,
                };
                view.activate_repo(repo_id, cx);
                view.open_popover_centered(PopoverKind::git_flow(repo_id, kind), window, cx);
            });
        });
    }

    pub(super) fn git_flow_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let (button, message) = if let Some(owner) =
            self.flow.owner.as_ref().filter(|o| o.dialog_open)
        {
            let window = owner.window;
            let name =
                crate::workspaces::with_workspace_for_window(cx, window.window_id(), |workspace| {
                    format!("the “{}” window", workspace.display_name())
                })
                .unwrap_or_else(|| "the repository window".into());
            let button = components::Button::new("repository_git_flow_show_window", "Show window")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, move |_, _, _, cx| {
                    cx.defer(move |cx| crate::app::activate_gitcomet_window(cx, window.into()));
                });
            (
                Some(button),
                format!("Continue in {name} to finish the open dialog.").into(),
            )
        } else {
            let button = self.flow.status.action().map(|action| {
                components::Button::new("repository_git_flow_action", action)
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, |view, _, _, cx| view.open_git_flow(cx))
            });
            (button, self.flow.status.detail())
        };
        let card = if let Some(button) = button {
            components::settings_card_with_action("repository_git_flow", "Git Flow", button, theme)
        } else {
            components::settings_card("repository_git_flow", "Git Flow", theme)
        };
        let detail = || {
            div()
                .px_2()
                .text_size(theme.ui_text(13.))
                .text_color(theme.colors.foreground.secondary)
        };
        card.child(self.checkout_header(theme))
            .child(detail().pt_2().child(message))
            .when(self.dirty(cx) && matches!(self.save_state, super::SaveState::Idle), |card| {
                card.child(detail().child("Git Flow uses the checkout shown above. Save or discard the name before switching worktrees."))
            })
    }
}
