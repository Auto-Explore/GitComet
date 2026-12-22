//! What the commit box starts from, and the text Amend sets aside.

use super::DetailsPaneView;
use crate::view::commit_template::CommitTemplate;
use gitcomet_core::commit_message::MessageInBox;
use gitcomet_state::model::RepoId;
use gpui::{App, SharedString, point, px};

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
