//! Remote prompts: add a remote, edit its URL, and push with or set an
//! upstream.

use super::*;

pub(in crate::view::panels::popover) fn upstream_prompt_submission(
    kind: &PopoverKind,
    remote: String,
    remote_branch: String,
) -> Option<Msg> {
    let PopoverKind::PushSetUpstreamPrompt {
        repo_id,
        configure_only_for,
        ..
    } = kind
    else {
        return None;
    };
    Some(match configure_only_for {
        Some(local_branch) => Msg::SetUpstreamBranch {
            repo_id: *repo_id,
            branch: local_branch.clone(),
            upstream: Upstream {
                remote,
                branch: remote_branch,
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
            configure_only_for,
            ..
        }) = &self.popover
        else {
            return Some(OPEN_REPO_REASON);
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id) else {
            return Some(OPEN_REPO_REASON);
        };
        if let Some(branch) = configure_only_for
            && !super::super::upstream_picker::local_branch_exists(repo, branch)
        {
            return Some(match &repo.branches {
                Loadable::Loading | Loadable::NotLoaded => "Wait for local branches to load.",
                Loadable::Error(_) => "Local branches could not be loaded.",
                Loadable::Ready(_) => "The local branch no longer exists.",
            });
        }
        if self.selected_push_upstream_remote().is_none() {
            return Some(match &repo.remotes {
                Loadable::Loading | Loadable::NotLoaded => "Wait for remotes to load.",
                Loadable::Error(_) => "Remotes could not be loaded.",
                Loadable::Ready(_) => "Add a remote first.",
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
            repo_id, remote, ..
        } = self.popover.as_ref()?
        else {
            return None;
        };
        let repo = self.state.repos.iter().find(|repo| repo.id == *repo_id)?;
        push_set_upstream_prompt::selected_remote(repo, remote)
    }

    pub(in crate::view::panels::popover) fn select_push_upstream_remote(
        &mut self,
        selected: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id, remote, ..
        }) = self.popover.as_mut()
        else {
            return;
        };
        let is_configured = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == *repo_id)
            .map(push_set_upstream_prompt::remote_names)
            .is_some_and(|names| names.contains(&selected));
        if is_configured {
            *remote = selected;
        }
        self.sync_tag_push_previews(cx);
        self.push_upstream_remote_menu_open = false;
        self.push_upstream_remote_selected_index = None;
        cx.notify();
    }

    pub(in crate::view::panels::popover) fn submit_push_set_upstream(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(kind @ PopoverKind::PushSetUpstreamPrompt { .. }) = self.popover.clone() else {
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
        let message = if let Some(mode) = self.push_upstream_tag_mode {
            let PopoverKind::PushSetUpstreamPrompt { repo_id, .. } = &kind else {
                return;
            };
            let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id) else {
                return;
            };
            let Some(mut request) = tag_push::request(repo, mode, &self.state.large_file_settings)
            else {
                return;
            };
            request.remote = remote;
            request.branch = branch;
            request.set_upstream = true;
            Msg::PushWithTags {
                repo_id: *repo_id,
                request,
            }
        } else {
            let Some(message) = upstream_prompt_submission(&kind, remote, branch) else {
                return;
            };
            message
        };
        self.store.dispatch(message);
        self.close_popover(cx);
    }
}
