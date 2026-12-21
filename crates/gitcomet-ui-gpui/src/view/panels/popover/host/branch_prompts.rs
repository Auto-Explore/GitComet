//! Branch prompts: create, rename, check out a remote branch, and the
//! inline branch picker; each validates its fields and dispatches.

use super::*;

fn branch_name_disabled_reason(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Enter a branch name.")
    } else {
        (!is_submittable_branch_name(name)).then_some("Complete the branch name after the slash.")
    }
}

impl PopoverHost {
    /// Return the destination dialog for a first push. The caller owns focus
    /// restoration when a command can run immediately.
    pub(in crate::view::panels::popover) fn run_branch_op(
        &mut self,
        repo_id: RepoId,
        op: gitcomet_state::msg::BranchOp,
    ) -> Option<PopoverKind> {
        use crate::view::branch_ops::NamedUpstream;
        match op {
            gitcomet_state::msg::BranchOp::Push(request) if request.set_upstream => {
                Some(PopoverKind::PushSetUpstreamPrompt {
                    repo_id,
                    remote: request.remote.clone(),
                    target: Some(NamedUpstream::Push(Box::new(request))),
                })
            }
            op => {
                self.store.dispatch(Msg::BranchOp { repo_id, op });
                None
            }
        }
    }

    pub(super) fn focus_branch_name(
        &self,
        name: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let focus = self.create_branch_input.update(cx, |input, cx| {
            input.clear_transient_key_presses();
            input.set_text(name.to_owned(), cx);
            cx.notify();
            input.focus_handle()
        });
        window.focus(&focus, cx);
    }

    pub(in crate::view::panels::popover) fn resolve_open_branch_exists_prompt(
        &self,
        choice: BranchExistsChoice,
    ) -> bool {
        let Some(PopoverKind::BranchExistsPrompt {
            repo_id,
            name,
            target,
            operation,
        }) = self.popover.as_ref()
        else {
            return false;
        };

        self.store.dispatch(Msg::ResolveBranchExistsPrompt {
            prompt: BranchExistsPromptState {
                repo_id: *repo_id,
                name: name.clone(),
                target: target.clone(),
                operation: operation.clone(),
            },
            choice,
        });
        true
    }

    pub(in crate::view::panels::popover) fn inline_branch_picker_active(&self) -> bool {
        matches!(
            self.popover,
            Some(PopoverKind::BranchPicker { .. })
                | Some(PopoverKind::CreateBranchFromRefPrompt {
                    source_selectable: true,
                    ..
                })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                    ..
                })
        )
    }

    pub(in crate::view::panels::popover) fn handle_inline_branch_picker_escape(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let source = match &self.popover {
            Some(PopoverKind::CreateBranchFromRefPrompt { .. }) => {
                branch_picker::source_label(&self.create_branch_source_target).to_owned()
            }
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                ..
            }) => self.worktree_ref_source_target.label(),
            _ => return self.close_popover(cx),
        };
        self.show_source_label(source, cx);
        self.branch_picker_selected_index = None;
        cx.notify();
    }

    fn show_source_label(&self, label: String, cx: &mut gpui::Context<Self>) {
        if let Some(input) = &self.branch_picker_search_input {
            input.update(cx, |input, cx| {
                input.clear_transient_key_presses();
                input.set_text(label, cx);
                cx.notify();
            });
        }
    }

    pub(in crate::view::panels::popover) fn handle_inline_branch_picker_select(
        &mut self,
        name: String,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match &self.popover {
            Some(PopoverKind::CreateBranchFromRefPrompt { .. }) => {
                self.show_source_label(branch_picker::source_label(&name).to_owned(), cx);
                self.create_branch_source_target = name;
                self.branch_picker_selected_index = None;
                cx.defer_in(window, |this, window, cx| {
                    if matches!(
                        this.popover,
                        Some(PopoverKind::CreateBranchFromRefPrompt { .. })
                    ) {
                        let focus = this
                            .create_branch_input
                            .read_with(cx, |input, _| input.focus_handle());
                        window.focus(&focus, cx);
                        cx.notify();
                    }
                });
                cx.notify();
            }
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                ..
            }) => {
                self.show_source_label(branch_picker::source_label(&name).to_owned(), cx);
                self.worktree_ref_source_target = WorktreeSource::Revision(name);
                self.update_worktree_folder(repo_id, cx);
                self.branch_picker_selected_index = None;
                let generation = self.menu_generation;
                cx.defer_in(window, move |this, window, cx| {
                    if this.menu_generation == generation {
                        use worktree_add_prompt::WorktreeAddBlocked;
                        let focus = match this.worktree_add_request(repo_id, cx) {
                            Ok(_) | Err(WorktreeAddBlocked::CheckedOut(_)) => {
                                this.worktree_focus.submit.clone()
                            }
                            Err(
                                WorktreeAddBlocked::FolderRequired
                                | WorktreeAddBlocked::FolderInUse,
                            ) => this.worktree_path_input.read(cx).focus_handle(),
                            Err(_) if this.worktree_add_create_branch => {
                                this.worktree_new_branch_input.read(cx).focus_handle()
                            }
                            Err(_) => this.worktree_path_input.read(cx).focus_handle(),
                        };
                        window.focus(&focus, cx);
                        cx.notify();
                    }
                    cx.on_next_frame(window, |this, _window, cx| {
                        this.suppress_worktree_submit_after_ref_enter = false;
                        cx.notify();
                    });
                });
                cx.notify();
            }
            Some(PopoverKind::BranchPicker {
                purpose: BranchPickerPurpose::Delete,
            }) => {
                let is_centered = matches!(self.popover_anchor, Some(PopoverAnchor::Centered));
                self.root_view.request(
                    RootRequest::SetForceDeleteBranchCentered(is_centered),
                    None,
                    cx,
                );
                self.store.dispatch(Msg::DeleteBranch { repo_id, name });
                self.close_popover(cx);
            }
            Some(PopoverKind::BranchPicker {
                purpose: purpose @ (BranchPickerPurpose::FastForward | BranchPickerPurpose::Push),
            }) => {
                use gitcomet_state::msg::BranchOp;
                let push = *purpose == BranchPickerPurpose::Push;
                let offer = self
                    .state
                    .repos
                    .iter()
                    .find(|repo| repo.id == repo_id)
                    .map(|repo| {
                        if push {
                            crate::view::branch_ops::push_branch(repo, &name).map(BranchOp::Push)
                        } else {
                            crate::view::branch_ops::fast_forward(repo, &name, true)
                                .map(BranchOp::FastForward)
                        }
                    });
                match offer {
                    Some(Ok(op)) => {
                        if let Some(prompt) = self.run_branch_op(repo_id, op) {
                            self.open_popover_centered(prompt, window, cx);
                        } else {
                            self.close_popover(cx);
                        }
                    }
                    // The picker stays open so another branch can be chosen.
                    Some(Err(reason)) => {
                        self.push_toast(components::ToastKind::Warning, reason.to_string(), cx);
                    }
                    None => self.close_popover(cx),
                }
            }
            Some(PopoverKind::BranchPicker {
                purpose: BranchPickerPurpose::RebaseOnto,
            }) => {
                self.open_popover_centered(
                    PopoverKind::RebaseOntoConfirm {
                        repo_id,
                        onto: format!("refs/heads/{name}"),
                    },
                    window,
                    cx,
                );
            }
            _ => {
                self.store.dispatch(Msg::CheckoutBranch { repo_id, name });
                self.close_popover(cx);
            }
        }
    }

    pub(in crate::view::panels::popover) fn create_branch_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let Some((repo_id, _)) = self.create_branch_prompt_repo_and_target() else {
            return Some("Select a starting point for the branch.");
        };
        if self.create_branch_checkout_enabled
            && self
                .state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .is_some_and(RepoState::is_bare)
        {
            return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
        }
        branch_name_disabled_reason(self.create_branch_input.read(cx).text())
    }

    pub(in crate::view::panels::popover) fn create_branch_prompt_repo_and_target(
        &self,
    ) -> Option<(RepoId, String)> {
        match &self.popover {
            Some(PopoverKind::CreateBranchFromRefPrompt {
                repo_id,
                source_selectable: true,
                ..
            }) => {
                let target = self.create_branch_source_target.clone();
                if target.is_empty() {
                    None
                } else {
                    Some((*repo_id, target))
                }
            }
            Some(PopoverKind::CreateBranchFromRefPrompt {
                repo_id, target, ..
            }) => Some((*repo_id, target.clone())),
            _ => None,
        }
    }

    pub(in crate::view::panels::popover) fn submit_create_branch(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.create_branch_disabled_reason(cx).is_some() {
            return;
        }
        let Some((repo_id, target)) = self.create_branch_prompt_repo_and_target() else {
            return;
        };
        let name = self
            .create_branch_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if !is_submittable_branch_name(&name) {
            return;
        }

        let checkout = match self.popover {
            Some(PopoverKind::CreateBranchFromRefPrompt { .. }) => {
                self.create_branch_checkout_enabled
            }
            _ => return,
        };

        if checkout {
            self.store.dispatch(Msg::CreateBranchAndCheckout {
                repo_id,
                name,
                target,
                force: false,
            });
        } else {
            self.store.dispatch(Msg::CreateBranch {
                repo_id,
                name,
                target,
            });
        }
        self.dismiss_inline_popover(window, cx);
    }

    pub(in crate::view::panels::popover) fn rename_branch_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let Some(PopoverKind::RenameBranchPrompt { name, .. }) = &self.popover else {
            return Some("Select a branch to rename.");
        };
        let new_name = self.create_branch_input.read(cx).text().trim();
        branch_name_disabled_reason(new_name)
            .or_else(|| (new_name == name).then_some("Enter a different branch name."))
    }

    pub(in crate::view::panels::popover) fn submit_rename_branch(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::RenameBranchPrompt { repo_id, name, .. }) = self.popover.clone()
        else {
            return;
        };
        let new_name = self
            .create_branch_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if !is_submittable_branch_name(&new_name) || new_name == name {
            return;
        }
        self.store.dispatch(Msg::RenameBranch {
            repo_id,
            old_name: name,
            new_name,
            force: false,
        });
        self.dismiss_inline_popover(window, cx);
    }

    /// Keep the typed name while the reflog is loading. The host dismisses
    /// the prompt if the next complete list no longer identifies the stash.
    fn stash_branch_target(&self) -> Result<(RepoId, StashTarget), &'static str> {
        let Some(PopoverKind::StashBranchPrompt { repo_id, stash }) = self.popover.as_ref() else {
            return Err("Select a stash.");
        };
        let repo = self.stash_repository(*repo_id)?;
        let target = repo.resolve_stash(stash).ok_or(match &repo.stashes {
            Loadable::Loading | Loadable::NotLoaded => "Wait for the stash list to load.",
            Loadable::Error(_) => "The stash list could not be loaded.",
            Loadable::Ready(_) => "This stash is no longer available.",
        })?;
        Ok((*repo_id, target))
    }

    pub(in crate::view::panels::popover) fn stash_branch_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        self.stash_branch_target()
            .err()
            .or_else(|| branch_name_disabled_reason(self.create_branch_input.read(cx).text()))
    }

    pub(in crate::view::panels::popover) fn submit_stash_branch(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok((repo_id, stash)) = self.stash_branch_target() else {
            return;
        };
        let name = self
            .create_branch_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if !is_submittable_branch_name(&name) {
            return;
        }
        if let stash_actions::Outcome::Submitted =
            self.act_on_stash(repo_id, &stash, stash_actions::Intent::Branch(name), cx)
        {
            self.dismiss_inline_popover(window, cx);
        }
    }

    pub(in crate::view::panels::popover) fn can_submit_checkout_remote_branch(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.create_branch_input
            .read_with(cx, |i, _| !i.text().trim().is_empty())
    }

    pub(in crate::view::panels::popover) fn submit_checkout_remote_branch(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::CheckoutRemoteBranchPrompt {
            repo_id,
            remote,
            branch,
        }) = self.popover.clone()
        else {
            return;
        };
        if !self.can_submit_checkout_remote_branch(cx) {
            return;
        }
        let local_branch = self
            .create_branch_input
            .read_with(cx, |i, _| i.text().trim().to_string());

        let local_branch_exists = self
            .state
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .and_then(|repo| match &repo.branches {
                Loadable::Ready(branches) => {
                    Some(branches.iter().any(|b| b.name == local_branch.as_str()))
                }
                _ => None,
            })
            .unwrap_or(false);
        if local_branch_exists {
            self.store.dispatch(Msg::ShowBranchExistsPrompt {
                prompt: BranchExistsPromptState {
                    repo_id,
                    name: local_branch,
                    target: format!("{remote}/{branch}"),
                    operation: BranchExistsPromptOperation::CheckoutRemoteBranch { remote, branch },
                },
            });
            return;
        }

        self.dispatch_checkout_remote_branch(
            repo_id,
            remote,
            branch,
            local_branch,
            CheckoutRemoteBranchMode::Create,
            cx,
        );
    }

    pub(in crate::view::panels::popover) fn dispatch_checkout_remote_branch(
        &mut self,
        repo_id: RepoId,
        remote: String,
        branch: String,
        local_branch: String,
        mode: CheckoutRemoteBranchMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.store.dispatch(Msg::CheckoutRemoteBranch {
            repo_id,
            remote,
            branch,
            local_branch,
            mode,
        });
        self.diff_renderer.update(cx, |pane, cx| {
            pane.rebuild_diff_cache(cx);
            cx.notify();
        });
        self.close_popover(cx);
    }
}
