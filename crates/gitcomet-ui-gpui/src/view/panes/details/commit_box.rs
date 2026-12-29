//! What the commit box starts from, and the text Amend sets aside.

use super::DetailsPaneView;
use crate::view::commit_template::CommitTemplate;
use crate::view::pending_commit::PendingCommit;
use gitcomet_core::commit_message::MessageInBox;
use gitcomet_state::model::{AppState, Loadable, RepoId, RepoState};
use gpui::{App, SharedString, point, px};
use rustc_hash::FxHashMap;

#[derive(Default)]
pub(super) struct CommitBox {
    /// The active repository's template, as last known.
    template: Option<SharedString>,
    /// The template the box was filled with; `None` once anything else was
    /// put in.
    filled_with: Option<SharedString>,
    /// The text amend replaced with HEAD's message, which amend off puts
    /// back; empty when nothing was written. `None` while not amending.
    pub(super) set_aside: Option<SharedString>,
    /// Merge messages a commit used up. The store keeps one until it has
    /// asked Git again.
    spent_merges: FxHashMap<RepoId, SharedString>,
}

impl CommitBox {
    /// The message of the merge `repo` is in, unless it was committed.
    pub(super) fn merge_message(&self, repo: &RepoState) -> Option<SharedString> {
        let Loadable::Ready(Some(message)) = &repo.merge_commit_message else {
            return None;
        };
        let spent = self.spent_merges.get(&repo.id);
        (spent.map(SharedString::as_ref) != Some(message.as_str())).then(|| message.clone().into())
    }

    pub(super) fn spend_merge(&mut self, repo_id: RepoId, commit: &PendingCommit) {
        if let Some(message) = &commit.prepared_message {
            self.spent_merges.insert(repo_id, message.clone());
        }
    }

    /// Git has answered since, so a later merge may use the same words.
    pub(super) fn forget_spent_merges(&mut self, state: &AppState) {
        self.spent_merges.retain(|repo_id, spent| {
            state.repos.iter().any(|repo| {
                repo.id == *repo_id
                    && matches!(
                        &repo.merge_commit_message,
                        Loadable::Ready(Some(message)) if message == spent.as_ref()
                    )
            })
        });
    }
}

impl DetailsPaneView {
    pub(in crate::view) fn message_in_box(&self, cx: &App) -> MessageInBox {
        MessageInBox::of(
            &self.commit_message_editor.read(cx).text(cx),
            self.commit_box.filled_with.as_deref(),
        )
    }

    /// What the user wrote, empty while the box holds only the template.
    pub(in crate::view) fn written_message(&self, cx: &App) -> SharedString {
        match self.message_in_box(cx) {
            MessageInBox::Blank | MessageInBox::UntouchedTemplate => SharedString::default(),
            MessageInBox::Written => self.commit_message_editor.read(cx).text(cx).into(),
        }
    }

    /// The message Git prepared for the next commit of `repo`: a merge's, or
    /// a staged revert's while the box still holds it, since the store keeps
    /// that one after its commit.
    pub(in crate::view) fn prepared_message(
        &self,
        repo: &RepoState,
        cx: &App,
    ) -> Option<SharedString> {
        if let Some(message) = self.commit_box.merge_message(repo) {
            return Some(message);
        }
        let (_, suggested) = self.applied_commit_suggestions.get(&repo.id)?;
        let suggested = suggested.as_ref()?;
        let held = match &self.commit_box.set_aside {
            Some(text) => text.clone(),
            None => self.commit_message_editor.read(cx).text(cx).into(),
        };
        (self.active_repo_id() == Some(repo.id) && held == *suggested)
            .then(|| suggested.clone().into())
    }

    /// Whether the user wrote nothing, so the box may be filled.
    pub(super) fn commit_message_is_empty(&self, cx: &App) -> bool {
        self.message_in_box(cx) != MessageInBox::Written
    }

    pub(super) fn set_commit_message_programmatically(
        &mut self,
        message: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commit_box.filled_with = None;
        self.commit_message_editor
            .update(cx, |editor, cx| editor.set_text(message, cx));
        self.commit_message_scroll
            .set_offset(point(px(0.0), px(0.0)));
    }

    /// An empty box, or one with the project's template.
    pub(super) fn start_commit_message(&mut self, cx: &mut gpui::Context<Self>) {
        let template = self.commit_box.template.clone();
        let text = template.clone().unwrap_or_default();
        self.set_commit_message_programmatically(text.to_string(), cx);
        self.commit_box.filled_with = template;
    }

    /// Puts back `kept`, a draft or a text set aside, or starts over without one.
    pub(super) fn restore_commit_message(
        &mut self,
        kept: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        match kept.filter(|kept| !kept.is_empty()) {
            Some(kept) => self.set_commit_message_programmatically(kept.to_string(), cx),
            None => self.start_commit_message(cx),
        }
    }

    /// A commit from the Commit Changes dialog is done, so the box starts over
    /// if it still holds a message that commit used up. So does the tab's
    /// draft.
    pub(in crate::view) fn finish_dialog_commit(
        &mut self,
        repo_id: RepoId,
        commit: &PendingCommit,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commit_box.spend_merge(repo_id, commit);
        if self.active_repo_id() != Some(repo_id) {
            let drafts = &mut self.commit_message_drafts;
            if drafts
                .get(&repo_id)
                .is_some_and(|draft| commit.spent(draft))
            {
                drafts.remove(&repo_id);
            }
        } else if self.commit_amend_enabled {
            let set_aside = &mut self.commit_box.set_aside;
            if set_aside.as_deref().is_some_and(|text| commit.spent(text)) {
                *set_aside = Some(SharedString::default());
            }
        } else if commit.spent(&self.commit_message_editor.read(cx).text(cx)) {
            self.start_commit_message(cx);
            cx.notify();
        }
    }

    /// Fills a new pane from a repository that may be loaded already, as in a
    /// second window.
    pub(super) fn open_commit_message(&mut self, cx: &mut gpui::Context<Self>) {
        self.enter_commit_message(None, self.active_repo_id(), cx);
        let prepared = self
            .active_repo()
            .and_then(|repo| self.prepared_message(repo, cx));
        if let Some(message) = prepared {
            self.set_commit_message_programmatically(message.to_string(), cx);
        }
    }

    /// Shows the message of the tab being entered, after the leaving tab's
    /// was kept. Returns whether the box then holds a draft.
    pub(super) fn enter_commit_message(
        &mut self,
        leaving: Option<RepoId>,
        entering: Option<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.commit_amend_enabled = false;
        self.pending_amend_prefill = None;
        self.switch_message_drafts(leaving, entering, cx);
        self.commit_box.template = self
            .active_repo()
            .and_then(|repo| CommitTemplate::of(repo).text());
        let draft = entering.and_then(|repo_id| self.commit_message_drafts.get(&repo_id).cloned());
        self.restore_commit_message(draft, cx);
        !self.commit_message_is_empty(cx)
    }

    /// The branch or the template file may have changed: a box the user has
    /// not written in follows.
    pub(super) fn follow_commit_template(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(CommitTemplate::Known(template)) = self.active_repo().map(CommitTemplate::of)
        else {
            return;
        };
        if self.commit_box.template == template {
            return;
        }
        self.commit_box.template = template;
        if !self.commit_amend_enabled && self.commit_message_is_empty(cx) {
            self.start_commit_message(cx);
        }
    }
}
