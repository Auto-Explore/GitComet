//! Repository prompts: tags, clones, stashes, commits, squashes, worktrees,
//! and submodules.

use super::*;
use crate::view::commit_template::CommitTemplate;
use crate::view::pending_commit::PendingCommit;
use gitcomet_core::commit_message::MessageInBox;

impl PopoverHost {
    /// Validates the repo's current multi-selection against its loaded log and
    /// HEAD, returning a squash plan when the selection is eligible. Shared by
    /// the squash prompt's render, prefill, and submit paths so they always
    /// agree on the range.
    pub(in crate::view) fn squash_plan_for_repo_id(
        &self,
        repo_id: RepoId,
    ) -> Option<gitcomet_core::squash::SquashPlan> {
        let repo = self.state.repos.iter().find(|r| r.id == repo_id)?;
        repo.history_squash_plan()
    }

    /// Populates the squash prompt's inputs from the loaded message preview.
    /// Only fires when the preview matches the live plan's range (never a stale
    /// preview from an earlier selection) and only while both inputs are still
    /// empty for a range not yet prefilled (never over the user's own text).
    pub(in crate::view::panels::popover) fn sync_squash_prompt_prefill(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::SquashPrompt { repo_id }) = self.popover else {
            return;
        };
        let Some(plan) = self.squash_plan_for_repo_id(repo_id) else {
            return;
        };
        let repo = self.state.repos.iter().find(|r| r.id == repo_id);
        let Some(Loadable::Ready(preview)) = repo.map(|repo| &repo.history_state.squash_preview)
        else {
            return;
        };
        // The preview must belong to the range currently planned, not a leftover
        // from a previous prompt whose PrepareSquash dispatch has not landed yet.
        if preview.oldest != plan.oldest || preview.head != plan.head {
            return;
        }
        let range = (plan.oldest.clone(), plan.head.clone());
        if self.squash_prompt_prefilled_range.as_ref() == Some(&range) {
            return;
        }
        // Empty inputs mean the user has not typed anything for this range yet;
        // if they had, we must not overwrite it.
        let inputs_empty = self
            .squash_message_input
            .read_with(cx, |input, _| input.text().is_empty())
            && self
                .squash_description_input
                .read_with(cx, |input, _| input.text().is_empty());
        if !inputs_empty {
            return;
        }

        let subject = preview.subject.clone();
        let body = preview.body.clone();
        self.squash_prompt_prefilled_range = Some(range);
        self.squash_message_input.update(cx, |input, cx| {
            input.set_text(subject, cx);
            cx.notify();
        });
        self.squash_description_input.update(cx, |input, cx| {
            input.set_text(body, cx);
            cx.notify();
        });
    }

    /// Reads the squash prompt inputs, builds the final message, and dispatches
    /// the squash against the live plan. No-ops if the selection is no longer
    /// eligible or the subject is empty.
    pub(in crate::view::panels::popover) fn submit_squash(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(PopoverKind::SquashPrompt { repo_id }) = self.popover else {
            return;
        };
        let Some(plan) = self.squash_plan_for_repo_id(repo_id) else {
            return;
        };
        let subject = self
            .squash_message_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if subject.is_empty() {
            return;
        }
        let body = self
            .squash_description_input
            .read_with(cx, |input, _| input.text().to_string());
        let message = if body.trim().is_empty() {
            subject
        } else {
            format!("{subject}\n\n{}", body.trim_end())
        };
        self.store.dispatch(Msg::SquashCommits {
            repo_id,
            oldest: plan.oldest,
            expected_head: plan.head,
            message,
            count: plan.commit_count,
        });
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn create_tag_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let name = self.create_tag_input.read(cx).text();
        if !matches!(self.popover, Some(PopoverKind::CreateTagPrompt { .. }))
            || name.trim().is_empty()
        {
            return Some("Enter a tag name.");
        }
        (!is_submittable_branch_name(name)).then_some("Complete the tag name after the slash.")
    }

    pub(in crate::view::panels::popover) fn clone_repo_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        if !matches!(self.popover, Some(PopoverKind::CloneRepo))
            || self.clone_repo_url_input.read(cx).text().trim().is_empty()
        {
            return Some("Enter a repository URL or path.");
        }
        self.clone_repo_parent_dir_input
            .read(cx)
            .text()
            .trim()
            .is_empty()
            .then_some("Choose a destination parent folder.")
    }

    pub(in crate::view::panels::popover) fn can_submit_submodule_change_pointer(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        matches!(
            self.popover,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::ChangePointerPrompt { .. }),
                ..
            })
        ) && self
            .submodule_ref_input
            .read_with(cx, |input, _| !input.text().trim().is_empty())
    }

    pub(in crate::view::panels::popover) fn submit_create_tag(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::CreateTagPrompt { repo_id, target }) = self.popover.clone() else {
            return;
        };

        let name = self
            .create_tag_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if !is_submittable_branch_name(&name) {
            return;
        }

        let annotated = self.create_tag_annotated;
        let message = if annotated {
            let msg = self
                .create_tag_message_input
                .read_with(cx, |input, _| input.text().trim().to_string());
            Some(msg)
        } else {
            None
        };

        self.store.dispatch(Msg::CreateTag {
            repo_id,
            name,
            target,
            message,
            annotated,
        });
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn submit_clone_repo(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if !matches!(self.popover, Some(PopoverKind::CloneRepo)) {
            return;
        }

        let url = self
            .clone_repo_url_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        let parent = self
            .clone_repo_parent_dir_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if url.is_empty() || parent.is_empty() {
            return;
        }

        let repo_name = clone_repo_name_from_url(&url);
        let dest = std::path::PathBuf::from(parent).join(repo_name);
        self.store.dispatch(Msg::CloneRepo { url, dest });
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn submit_annex_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(prompt)),
        }) = self.popover.clone()
        else {
            return;
        };
        let text = self
            .submodule_ref_input
            .read_with(cx, |input, _| input.text().to_string());
        let unused =
            annex_prompt::droppable_unused(self.state.repos.iter().find(|r| r.id == repo_id));
        let Ok(command) = annex_prompt::prompt_command(&prompt, &text, unused.ok()) else {
            return;
        };
        self.store
            .dispatch(Msg::RunLargeFileCommand { repo_id, command });
        self.dismiss_inline_popover(window, cx);
    }

    pub(in crate::view::panels::popover) fn submit_submodule_change_pointer(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::ChangePointerPrompt { path }),
        }) = self.popover.clone()
        else {
            return;
        };

        let reference = self
            .submodule_ref_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if reference.is_empty() {
            return;
        }

        self.store.dispatch(Msg::ChangeSubmodulePointer {
            repo_id,
            path,
            reference,
        });
        self.dismiss_inline_popover(window, cx);
    }

    pub(in crate::view::panels::popover) fn submit_commit_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.commit_prompt_disabled_reason(cx).is_some() {
            return;
        }
        let Some(PopoverKind::CommitPrompt { repo_id }) = self.popover.clone() else {
            return;
        };
        let message = self
            .commit_prompt_message_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        if message.is_empty() {
            return;
        }
        // As the commit form does: first ask about the submodule changes the
        // commit would leave behind.
        let submodules = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(crate::view::panels::layout::submodules_left_behind)
            .unwrap_or_default();
        if !submodules.is_empty() {
            self.save_commit_prompt_draft(cx);
            let prompt = crate::view::SubmoduleLeaveBehindPrompt::new(
                repo_id,
                submodules,
                &message,
                false,
                Some(message.clone()),
            );
            self.open_popover_centered(
                PopoverKind::SubmoduleLeaveBehindConfirm(prompt),
                window,
                cx,
            );
            return;
        }
        self.commit_from_palette(repo_id, message, None, cx);
        self.dismiss_inline_popover(window, cx);
    }

    /// Commits the palette's `message` in `repo_id` as the commit form would:
    /// stashing `shelve` first, and recorded in the parent when the tab's
    /// form records there. The answer to a question asked for one tab
    /// commits nothing once another tab is active.
    pub(in crate::view::panels::popover) fn commit_from_palette(
        &mut self,
        repo_id: RepoId,
        message: String,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_repo().map(|repo| repo.id) != Some(repo_id) {
            return;
        }
        let details = self.details_pane.read(cx);
        let parent_message = details.parent_message_for(repo_id, false, cx);
        let mut pending = PendingCommit::new(&self.state, repo_id, false, message.clone().into());
        pending.parent_message = parent_message.clone().map(SharedString::from);
        pending.prepared_message = self
            .active_repo()
            .and_then(|repo| details.prepared_message(repo, cx));
        self.store
            .dispatch(crate::view::panels::layout::CommitOptions::default().msg(
                repo_id,
                message,
                shelve,
                parent_message,
            ));
        self.pending_commit_prompts.insert(repo_id, pending);
    }

    pub(in crate::view::panels::popover) fn advance_pending_commit_prompts(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = Arc::clone(&self.state);
        let mut pending_commits = std::mem::take(&mut self.pending_commit_prompts);
        let before = pending_commits.len();
        pending_commits.retain(|repo_id, pending| {
            // Without git the store drops the commit and never logs a result.
            if !state.git_runtime.is_available()
                || !state.repos.iter().any(|repo| repo.id == *repo_id)
            {
                return false;
            }
            let result = pending.advance(&state);
            if result == Some(true) {
                self.details_pane.update(cx, |pane, cx| {
                    pane.finish_dialog_commit(*repo_id, pending, cx);
                });
                // A parent message the commit used is spent, as after the
                // commit form's own commit.
                if let Some(sent) = &pending.parent_message {
                    let active = state.active_repo == Some(*repo_id);
                    self.details_pane.update(cx, |pane, cx| {
                        if pane.parent_message.clear_sent(*repo_id, active, sent, cx) {
                            cx.notify();
                        }
                    });
                }
                if self
                    .commit_prompt_message
                    .drafts
                    .get(repo_id)
                    .is_some_and(|draft| draft.trim() == pending.message.as_ref())
                {
                    self.commit_prompt_message.drafts.remove(repo_id);
                }
                if self.popover == Some(PopoverKind::CommitPrompt { repo_id: *repo_id })
                    && self.commit_prompt_message_input.read(cx).text().trim()
                        == pending.message.as_ref()
                {
                    // What the dialog showed was committed, so an older draft goes too.
                    self.commit_prompt_message.drafts.remove(repo_id);
                    self.restore_commit_prompt_message(*repo_id, cx);
                }
            }
            !(result.is_some() && pending.settled())
        });
        // The host fingerprint does not cover the submit gate, so re-render
        // the Commit button once a commit settles.
        if pending_commits.len() != before {
            cx.notify();
        }
        self.pending_commit_prompts = pending_commits;
        self.leave_spent_prepared_message(cx);
    }

    /// An open dialog showing a message Git prepared, untouched, starts over
    /// once that message is no longer for the next commit.
    fn leave_spent_prepared_message(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(PopoverKind::CommitPrompt { repo_id }) = self.popover else {
            return;
        };
        let CommitPromptStart::Prepared(message) = &self.commit_prompt_message.start else {
            return;
        };
        let untouched = self.commit_prompt_message_input.read(cx).text().trim() == message.trim();
        let current = self.commit_prompt_start(repo_id, cx);
        if untouched && !matches!(&current, CommitPromptStart::Prepared(now) if now == message) {
            self.restore_commit_prompt_message(repo_id, cx);
        }
    }

    pub(in crate::view::panels::popover) fn save_commit_prompt_draft(
        &mut self,
        cx: &gpui::Context<Self>,
    ) {
        let Some(PopoverKind::CommitPrompt { repo_id }) = self.popover else {
            return;
        };
        let text = self.commit_prompt_message_input.read(cx).text();
        let written = self.message_in_commit_prompt(cx) == MessageInBox::Written
            && !matches!(
                &self.commit_prompt_message.start,
                CommitPromptStart::Prepared(message) if text.trim() == message.trim()
            );
        let drafts = &mut self.commit_prompt_message.drafts;
        if written {
            drafts.insert(repo_id, text.to_string().into());
        } else {
            drafts.remove(&repo_id);
        }
    }

    fn message_in_commit_prompt(&self, cx: &gpui::App) -> MessageInBox {
        let template = match &self.commit_prompt_message.start {
            CommitPromptStart::Template(template) => Some(template.as_ref()),
            CommitPromptStart::Draft | CommitPromptStart::Prepared(_) => None,
        };
        MessageInBox::of(self.commit_prompt_message_input.read(cx).text(), template)
    }

    /// Without a draft the dialog starts as the commit box does: from the
    /// message Git prepared, or else from the project's template.
    fn commit_prompt_start(&self, repo_id: RepoId, cx: &gpui::App) -> CommitPromptStart {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return CommitPromptStart::Draft;
        };
        let details = self.details_pane.read(cx);
        if let Some(message) = details.prepared_message(repo, cx) {
            return CommitPromptStart::Prepared(message);
        }
        CommitTemplate::of(repo)
            .text()
            .map_or(CommitPromptStart::Draft, CommitPromptStart::Template)
    }

    /// Shows the message the dialog kept for `repo_id`, or starts a new one.
    pub(in crate::view::panels::popover) fn restore_commit_prompt_message(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        let draft = self.commit_prompt_message.drafts.get(&repo_id).cloned();
        let start = match &draft {
            Some(_) => CommitPromptStart::Draft,
            None => self.commit_prompt_start(repo_id, cx),
        };
        self.commit_prompt_message.start = start.clone();
        self.commit_prompt_message_input.update(cx, |input, cx| {
            input.clear_transient_key_presses();
            match start {
                CommitPromptStart::Template(template) => {
                    input.set_text(template.to_string(), cx);
                    let summary_end = template.find('\n').unwrap_or(template.len());
                    input.set_caret(summary_end, cx);
                }
                CommitPromptStart::Prepared(message) => input.set_text(message.to_string(), cx),
                CommitPromptStart::Draft => {
                    input.set_text(draft.unwrap_or_default().to_string(), cx);
                }
            }
            cx.notify();
        });
        self.commit_prompt_message_scroll
            .set_offset(point(px(0.0), px(0.0)));
    }

    pub(in crate::view::panels::popover) fn commit_prompt_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let Some(repo) = self.active_repo() else {
            return Some(OPEN_REPO_REASON);
        };
        commit_disabled_reason(
            repo,
            self.pending_commit_prompts.contains_key(&repo.id),
            false,
            self.message_in_commit_prompt(cx),
        )
    }

    /// The `git worktree add` the open dialog's fields describe, or why Add is off.
    pub(in crate::view::panels::popover) fn worktree_add_request(
        &self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) -> Result<
        (
            std::path::PathBuf,
            gitcomet_core::services::WorktreeCheckout,
        ),
        worktree_add_prompt::WorktreeAddBlocked,
    > {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return Err(worktree_add_prompt::WorktreeAddBlocked::RepositoryClosed);
        };
        let folder = self.worktree_path_input.read(cx).text().to_string();
        let new_branch = self.worktree_new_branch_input.read(cx).text().to_string();
        worktree_add_prompt::worktree_add_request(
            repo,
            &self.state.repos,
            &worktree_add_prompt::WorktreeAddFields {
                folder: &folder,
                source: &self.worktree_ref_source_target,
                create_branch: self.worktree_add_create_branch,
                new_branch: &new_branch,
            },
        )
    }

    pub(in crate::view::panels::popover) fn submit_worktree_add(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.suppress_worktree_submit_after_ref_enter {
            return;
        }
        let Some(repo_id) = self.worktree_add_repo_id() else {
            return;
        };
        match self.worktree_add_request(repo_id, cx) {
            Ok((path, checkout)) => {
                self.store.dispatch(Msg::AddWorktree {
                    repo_id,
                    path,
                    checkout,
                    open_after: self.worktree_add_open_after,
                });
            }
            Err(worktree_add_prompt::WorktreeAddBlocked::CheckedOut(path)) => {
                let is_current = self
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo.id == repo_id && repo.spec.workdir == path);
                // The worktree the dialog started in is open already.
                if !is_current {
                    let _ = self
                        .root_view
                        .request(RootRequest::OpenRepoPath(path), None, cx);
                }
            }
            Err(_) => return,
        }
        self.close_popover(cx);
    }

    pub(in crate::view::panels::popover) fn submodule_add_disabled_reason(
        &self,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        if self.submodule_url_input.read(cx).text().trim().is_empty() {
            return Some("Enter the submodule URL.");
        }
        self.submodule_path_input
            .read(cx)
            .text()
            .trim()
            .is_empty()
            .then_some("Enter a path for the submodule.")
    }

    pub(in crate::view::panels::popover) fn submit_submodule_add(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
        }) = self.popover.clone()
        else {
            return;
        };
        if self.submodule_add_disabled_reason(cx).is_some() {
            return;
        }
        let url = self
            .submodule_url_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        let path_text = self
            .submodule_path_input
            .read_with(cx, |i, _| i.text().trim().to_string());
        let branch = self.submodule_branch_input.read_with(cx, |i, _| {
            let text = i.text().trim().to_string();
            if text.is_empty() { None } else { Some(text) }
        });
        let name = self.submodule_name_input.read_with(cx, |i, _| {
            let text = i.text().trim().to_string();
            if text.is_empty() { None } else { Some(text) }
        });
        let force = self.submodule_force_enabled;
        self.store.dispatch(Msg::AddSubmodule {
            repo_id,
            url,
            path: std::path::PathBuf::from(path_text),
            branch,
            name,
            force,
        });
        self.close_popover(cx);
    }
}
