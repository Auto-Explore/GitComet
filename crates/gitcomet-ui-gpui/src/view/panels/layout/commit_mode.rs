//! The commit form's switch between committing the staging area and
//! committing changes ticked in the checklist dialog, and that commit.

use super::*;
use gitcomet_core::domain::FileStatusKind;
use gitcomet_core::services::SequencerState;
use gitcomet_core::stash::CommitSelection;
use gitcomet_state::session;
use std::sync::Arc;

/// What the commit button commits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum CommitMode {
    /// The staging area as it is.
    #[default]
    Staged,
    /// Files, hunks or lines ticked in a checklist; the staging area is left
    /// alone.
    Selected,
}

impl CommitMode {
    pub(crate) const ALL: [Self; 2] = [Self::Staged, Self::Selected];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Selected => "selected",
        }
    }

    /// An unknown or missing key is Staged.
    pub(crate) fn parse(key: Option<&str>) -> Self {
        match key {
            Some("selected") => Self::Selected,
            _ => Self::Staged,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Staged => "Staged changes",
            Self::Selected => "Selected changes",
        }
    }

    /// The commit button's label and tooltip for `options`. In Selected
    /// mode the button opens the checklist first.
    pub(super) fn button_text(self, options: CommitOptions) -> (&'static str, &'static str) {
        let (label, tooltip) = options.button_text();
        match (self, options.amend, options.push_after) {
            (Self::Staged, ..) => (label, tooltip),
            (Self::Selected, false, false) => ("Commit Selected…", "Pick the changes to commit"),
            (Self::Selected, false, true) => (
                "Commit Selected & Push…",
                "Pick the changes to commit, then push",
            ),
            (Self::Selected, true, false) => (
                "Amend with Selected…",
                "Pick the changes to add to the previous commit",
            ),
            (Self::Selected, true, true) => (
                "Amend with Selected & Push…",
                "Pick the changes to add to the previous commit; published amends require explicit force push with lease",
            ),
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Staged => "Commit everything in the staging area",
            Self::Selected => {
                "Tick files, hunks or lines to commit; anything else staged stays staged"
            }
        }
    }
}

/// The commit mode every window shares, saved with the session.
pub(crate) struct CommitModeSetting(pub(crate) CommitMode);

gitcomet_ui_kit::global_state!(CommitModeSetting);

pub(crate) fn initialize_commit_mode(session: &session::UiSession, cx: &mut gpui::App) {
    if cx.try_read_global::<CommitModeSetting>().is_none() {
        gitcomet_ui_kit::globals::set(
            cx,
            CommitModeSetting(CommitMode::parse(session.commit_mode.as_deref())),
        );
    }
}

/// The mode the user chose, whether or not the active repository allows it.
pub(in crate::view) fn chosen_commit_mode(cx: &gpui::App) -> CommitMode {
    cx.try_read_global::<CommitModeSetting>()
        .map_or(CommitMode::Staged, |setting| setting.0)
}

/// Why `repo` must commit its staging area as it is just now.
pub(in crate::view) fn selected_commit_unavailable(repo: &RepoState) -> Option<&'static str> {
    if merge_in_progress(repo) || active_sequencer_state(repo) != SequencerState::None {
        return Some(
            "Selected changes is off during a merge, rebase, cherry-pick or revert. Commit staged changes or finish the operation first.",
        );
    }
    let conflicted = |entries: Option<&[gitcomet_core::domain::FileStatus]>| {
        entries.is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry.kind == FileStatusKind::Conflicted)
        })
    };
    if conflicted(repo.worktree_status_entries()) || conflicted(repo.staged_status_entries()) {
        return Some("Resolve conflicts before committing selected changes.");
    }
    None
}

impl DetailsPaneView {
    /// The mode the next commit in the active repository uses: Staged while
    /// that repository cannot commit selected changes.
    pub(in crate::view) fn effective_commit_mode(&self, cx: &gpui::App) -> CommitMode {
        match self.active_repo() {
            Some(repo) if selected_commit_unavailable(repo).is_none() => chosen_commit_mode(cx),
            _ => CommitMode::Staged,
        }
    }

    pub(in crate::view) fn set_commit_mode(
        &mut self,
        mode: CommitMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if chosen_commit_mode(cx) == mode {
            return;
        }
        gitcomet_ui_kit::globals::set(cx, CommitModeSetting(mode));
        let _ = crate::session_writes::persist_ui_settings(session::UiSettings {
            commit_mode: Some(mode.key().to_owned()),
            ..Default::default()
        });
        cx.notify();
    }

    pub(super) fn commit_mode_switch(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::from_percent(crate::ui_scale::current(cx).percent)
            .with_appearance(theme.metrics);
        let forced = self.active_repo().and_then(selected_commit_unavailable);
        let current = self.effective_commit_mode(cx);
        CommitMode::ALL
            .iter()
            .fold(
                components::SegmentedControl::new("commit_mode"),
                |control, &mode| {
                    control.segment(
                        components::Segment::new(
                            format!("commit_mode_{}", mode.key()),
                            mode.label(),
                        )
                        .selected(mode == current)
                        .disabled_reason(forced.filter(|_| mode == CommitMode::Selected))
                        .tooltip(mode.tooltip(), Vec::new()),
                    )
                },
            )
            .render(theme, scale, cx, |this, index, _window, cx| {
                this.set_commit_mode(CommitMode::ALL[index], cx);
            })
    }

    /// The form's trimmed message, which the checklist starts with.
    pub(in crate::view) fn commit_form_message(&self, cx: &gpui::App) -> String {
        self.commit_message_editor
            .read(cx)
            .text(cx)
            .trim()
            .to_owned()
    }

    /// The commit button's mode and why it is disabled, if it is.
    pub(super) fn commit_button_state(&self, cx: &gpui::App) -> (CommitMode, Option<&'static str>) {
        let mode = self.effective_commit_mode(cx);
        let reason = match mode {
            CommitMode::Staged => {
                self.disabled_reason_for(mode, Some(&self.commit_message_editor.read(cx).text(cx)))
            }
            CommitMode::Selected => self.disabled_reason_for(mode, None),
        };
        (mode, reason)
    }

    /// Opens the checklist for a selected commit with the form's message.
    pub(super) fn open_commit_selection(
        &mut self,
        push_after: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        let seed = StashSeed::Commit {
            repo_id,
            push_after,
            message: self.commit_form_message(cx),
        };
        self.open_popover_centered(PopoverKind::StashPrompt(seed), window, cx);
    }

    /// Commits the changes ticked in the checklist with `message`, which
    /// becomes the form's message so a success clears it as usual. Nothing
    /// is committed once another tab is active.
    pub(in crate::view) fn commit_selected(
        &mut self,
        repo_id: RepoId,
        push_after: bool,
        message: String,
        selection: Arc<CommitSelection>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.active_repo_id() != Some(repo_id) {
            return false;
        }
        self.commit_message_editor
            .update(cx, |editor, cx| editor.set_text(message, cx));
        self.dispatch_commit_with(push_after, None, Some(selection), cx)
    }
}

/// Why the form cannot commit selected changes in `repo`. The message is
/// only checked once it is known: the checklist asks for it too.
pub(super) fn selected_commit_disabled_reason(
    repo: &RepoState,
    pending: bool,
    amend: bool,
    message: Option<&str>,
) -> Option<&'static str> {
    if pending || repo.commit_in_flight > 0 {
        return Some(COMMIT_IN_FLIGHT_REASON);
    }
    if let Some(reason) = selected_commit_unavailable(repo) {
        return Some(reason);
    }
    if amend && let Some(reason) = amend_disabled_reason(repo) {
        return Some(reason);
    }
    let (staged, worktree) = (repo.staged_status_entries(), repo.worktree_status_entries());
    if staged.is_none() || worktree.is_none() {
        return Some(file_status_unavailable_reason(repo));
    }
    if staged.is_some_and(<[_]>::is_empty) && worktree.is_some_and(<[_]>::is_empty) {
        return Some("There are no changes to commit.");
    }
    message
        .is_some_and(|message| message.trim().is_empty())
        .then_some("Enter a commit message.")
}
