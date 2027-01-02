//! Remote prompts: add a remote, edit its URL, and push with or set an
//! upstream.

use super::*;
use crate::view::branch_ops::NamedUpstream;
use gitcomet_core::domain::Upstream;
use gitcomet_state::msg::BranchOp;

pub(in crate::view::panels::popover) fn upstream_prompt_submission(
    kind: &PopoverKind,
    repo: &gitcomet_state::model::RepoState,
    remote: String,
    remote_branch: String,
) -> Option<Msg> {
    let PopoverKind::PushSetUpstreamPrompt {
        repo_id, target, ..
    } = kind
    else {
        return None;
    };
    Some(match target {
        Some(NamedUpstream::Push(original)) => {
            let mut request = original.as_ref().clone();
            request.expected_remote_tip =
                crate::view::branch_ops::tracking_tip(repo, &remote, &remote_branch);
            request.expected_destinations = repo.push_destinations.get(&remote).copied();
            request.remote = remote;
            request.remote_branch = remote_branch;
            Msg::BranchOp {
                repo_id: *repo_id,
                op: BranchOp::Push(request),
            }
        }
        Some(NamedUpstream::Configure(local_branch)) => Msg::BranchOp {
            repo_id: *repo_id,
            op: BranchOp::SetUpstream {
                branch: local_branch.clone(),
                upstream: Upstream {
                    remote,
                    branch: remote_branch,
                },
            },
        },
        None => Msg::PushSetUpstream {
            repo_id: *repo_id,
            remote,
            branch: remote_branch,
        },
    })
}

impl PopoverHost {
    pub(in crate::view::panels::popover) fn remote_add_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        if self.remote_name_input.read(cx).text().trim().is_empty() {
            return Some("Enter a remote name.");
        }
        self.remote_url_input
            .read(cx)
            .text()
            .trim()
            .is_empty()
            .then_some("Enter the remote URL.")
    }

    pub(in crate::view::panels::popover) fn submit_remote_add(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
        }) = self.popover.clone()
        else {
            return;
        };
        if self.remote_add_disabled_reason(cx).is_some() {
            return;
        }
        let name = self
            .remote_name_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        let url = self
            .remote_url_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        self.store.dispatch(Msg::AddRemote { repo_id, name, url });
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn can_submit_remote_edit_url(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.remote_url_edit_input
            .read_with(cx, |i, _| !i.text().trim().is_empty())
    }

    pub(in crate::view::panels::popover) fn submit_remote_edit_url(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::Remote(RemotePopoverKind::EditUrlPrompt { name, kind }),
        }) = self.popover.clone()
        else {
            return;
        };
        if !self.can_submit_remote_edit_url(cx) {
            return;
        }
        let url = self
            .remote_url_edit_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        self.store.dispatch(Msg::SetRemoteUrl {
            repo_id,
            name,
            url,
            kind,
        });
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn push_set_upstream_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            target,
            remote,
        }) = &self.popover
        else {
            return Some(OPEN_REPO_REASON);
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id) else {
            return Some(OPEN_REPO_REASON);
        };
        if let Some(branch) = target
            && !super::super::remote_branch_picker::local_branch_exists(repo, branch.branch())
        {
            return Some(match &repo.branches {
                Loadable::Loading | Loadable::NotLoaded => "Wait for local branches to load.",
                Loadable::Error(_) => "Local branches could not be loaded.",
                Loadable::Ready(_) => "The local branch no longer exists.",
            });
        }
        if let Some(NamedUpstream::Push(request)) = target {
            if repo.remote_branches.ready().is_none() {
                return Some("Wait for remote branches to load.");
            }
            if repo
                .local_branch(&request.local_branch)
                .is_none_or(|local| {
                    local.target != request.local_tip || local.configured_upstream().is_some()
                })
                || repo.push_destinations.get(remote).copied() != request.expected_destinations
            {
                return Some("The branch or remote changed. Reopen Push branch.");
            }
        }
        if target.is_none()
            && let Some(pending) = &self.pending_tag_push
            && (self.active_repo_id() != Some(*repo_id)
                || !pending.matches(repo, &self.state.large_file_settings))
        {
            return Some(super::super::tag_push::CHANGED);
        }
        if self.selected_push_upstream_remote().is_none() {
            return Some(match &repo.remotes {
                Loadable::Loading | Loadable::NotLoaded => "Wait for remotes to load.",
                Loadable::Error(_) => "Remotes could not be loaded.",
                Loadable::Ready(remotes) if remotes.is_empty() => "Add a remote first.",
                Loadable::Ready(_) => "Select a remote.",
            });
        }
        self.push_upstream_branch_input
            .read(cx)
            .text()
            .trim()
            .is_empty()
            .then_some("Enter a remote branch name.")
    }

    pub(in crate::view::panels::popover) fn selected_push_upstream_remote(&self) -> Option<String> {
        let PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote,
            target,
        } = self.popover.as_ref()?
        else {
            return None;
        };
        let repo = self.state.repos.iter().find(|repo| repo.id == *repo_id)?;
        if let Some(pending) = &self.pending_tag_push {
            // A tag confirmation cannot silently fall back to another remote.
            return pending.accepts_remote(repo, remote).then(|| remote.clone());
        }
        if matches!(target, Some(NamedUpstream::Push(_))) {
            return super::super::tag_push::remote(repo, remote).map(|r| r.name.clone());
        }
        push_set_upstream_prompt::selected_remote(repo, remote)
    }

    pub(in crate::view::panels::popover) fn select_push_upstream_remote(
        &mut self,
        selected: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote,
            target,
        }) = self.popover.as_mut()
        else {
            return;
        };
        if let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id)
            && let Some(configured) = super::super::tag_push::remote(repo, &selected)
        {
            if let Some(pending) = &mut self.pending_tag_push {
                pending.selected_url = configured.url.clone();
                pending.original.expected_destinations =
                    repo.push_destinations.get(&selected).copied();
            }
            if let Some(NamedUpstream::Push(request)) = target {
                request.expected_destinations = repo.push_destinations.get(&selected).copied();
            }
            *remote = selected;
        }
        self.sync_tag_push_previews(cx);
        self.push_upstream_remote_menu_open = false;
        self.push_upstream_remote_selected_index = None;
        cx.notify();
    }

    pub(in crate::view::panels::popover) fn submit_push_set_upstream(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(kind @ PopoverKind::PushSetUpstreamPrompt { repo_id, .. }) = self.popover.clone()
        else {
            return;
        };
        if self.push_set_upstream_disabled_reason(cx).is_some() {
            return;
        }
        let Some(remote) = self.selected_push_upstream_remote() else {
            return;
        };
        let branch = self
            .push_upstream_branch_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        let message = if let Some(pending) = &self.pending_tag_push {
            let PopoverKind::PushSetUpstreamPrompt { repo_id, .. } = &kind else {
                return;
            };
            let Some(live) = self.store.snapshot() else {
                return;
            };
            let Some(repo) = live.repos.iter().find(|repo| repo.id == *repo_id) else {
                return;
            };
            if live.active_repo != Some(*repo_id)
                || !pending.matches(repo, &live.large_file_settings)
                || !pending.accepts_remote(repo, &remote)
            {
                self.push_toast(
                    components::ToastKind::Warning,
                    super::super::tag_push::CHANGED.into(),
                    cx,
                );
                return;
            }
            let mut request = pending.original.clone();
            request.remote = remote;
            request.branch = branch;
            request.set_upstream = true;
            Msg::PushWithTags {
                repo_id: *repo_id,
                push: gitcomet_state::msg::TagPushCommand {
                    opening: repo.lifetime_id(),
                    request,
                },
            }
        } else {
            let PopoverKind::PushSetUpstreamPrompt { repo_id, .. } = &kind else {
                return;
            };
            let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id) else {
                return;
            };
            let Some(message) = upstream_prompt_submission(&kind, repo, remote, branch) else {
                return;
            };
            message
        };
        if !self.submit_push(repo_id, message, window, cx) {
            self.close_popover(cx);
        }
    }
}
