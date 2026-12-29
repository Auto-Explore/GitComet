//! Editing the shown commit's message in the commit details.

use super::*;
use gitcomet_core::domain::{CommitDetails, FileStatusKind};
use gitcomet_core::squash::FirstParentPosition;
use gitcomet_state::model::BareModeConversionState;

/// Whether and how the shown commit's message can be edited, worked out
/// once per render.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct CommitRewordAvailability {
    /// Why the message cannot be edited right now, worded for a tooltip;
    /// `None` when it can.
    pub(in crate::view) blocker: Option<&'static str>,
    /// The upstream (`origin/main`) that already has the commit, so updating
    /// it rewrites published history.
    pub(in crate::view) published_on: Option<String>,
    /// What HEAD is on in a bare repository, its branch or `HEAD` itself:
    /// updating the commit rewrites that where others fetch it, and no push
    /// comes after it that could still ask.
    pub(in crate::view) rewrites_in_bare: Option<String>,
}

impl CommitRewordAvailability {
    /// Whether an update names something it rewrites for others, which takes
    /// a second submit.
    pub(in crate::view) fn asks_to_confirm(&self) -> bool {
        self.published_on.is_some() || self.rewrites_in_bare.is_some()
    }

    /// What a submit of `message` asks to confirm beside these warnings.
    fn confirmation(&self, message: &str) -> CommitRewordConfirmation {
        CommitRewordConfirmation {
            message: message.to_owned(),
            published_on: self.published_on.clone(),
            rewrites_in_bare: self.rewrites_in_bare.clone(),
        }
    }

    /// Whether `asked` was for `message` beside the warnings shown now.
    fn is_confirmed_by(&self, asked: &CommitRewordConfirmation, message: &str) -> bool {
        asked.message == message
            && asked.published_on == self.published_on
            && asked.rewrites_in_bare == self.rewrites_in_bare
    }
}

/// HEAD is amended, merge or not. An older commit must sit on HEAD's linear
/// first-parent history, whose commits are replayed on top of it. Where that
/// takes a rebase, it also needs a clean worktree and a single parent.
pub(in crate::view) fn commit_reword_availability(
    repo: &RepoState,
    details: &CommitDetails,
) -> CommitRewordAvailability {
    // The reducer drops what arrives during a bare-mode conversion before
    // recording the request, which would leave the submitted editor waiting.
    // A bare repository has no working tree for a rebase.
    let converting = matches!(
        repo.bare_mode_conversion,
        BareModeConversionState::Converting | BareModeConversionState::Reopening
    );
    if converting || (repo.is_bare() && !repo.reword.in_place) {
        return CommitRewordAvailability {
            blocker: repo.worktree_unavailable_reason(),
            ..Default::default()
        };
    }
    if repo.history_rewrite_busy() {
        return CommitRewordAvailability {
            blocker: Some("Finish the running Git operation to edit this commit's message"),
            ..Default::default()
        };
    }
    let position = repo.first_parent_position_from_head(&details.id);
    let blocker = match position {
        FirstParentPosition::Linear { distance: 0 } => None,
        FirstParentPosition::Linear { .. } if repo.reword.in_place => None,
        _ if details.parent_ids.len() > 1 => {
            Some("A merge commit's message can only be edited while it is HEAD")
        }
        FirstParentPosition::Linear { .. } if details.parent_ids.is_empty() => {
            Some("The root commit's message can only be edited while it is HEAD")
        }
        FirstParentPosition::Linear { .. } => uncommitted_changes_blocker(repo),
        FirstParentPosition::BelowMerge => {
            Some("A merge after this commit keeps its message from being edited")
        }
        FirstParentPosition::NotFound => {
            Some("Only commits in the current branch's loaded history can be edited")
        }
    };
    let published_on = match (blocker, position) {
        (None, FirstParentPosition::Linear { distance }) => published_upstream(repo, distance),
        _ => None,
    };
    CommitRewordAvailability {
        blocker,
        published_on,
        rewrites_in_bare: (blocker.is_none() && repo.is_bare()).then(|| head_target(repo)),
    }
}

/// What HEAD is on, which is what a rewrite moves: its branch, or `HEAD` while
/// it is detached or its branch has not been read.
fn head_target(repo: &RepoState) -> String {
    match &repo.head_branch {
        Loadable::Ready(branch) => branch.clone(),
        _ => "HEAD".to_string(),
    }
}

#[cfg(test)]
pub(in crate::view) fn commit_reword_blocker(
    repo: &RepoState,
    details: &CommitDetails,
) -> Option<&'static str> {
    commit_reword_availability(repo, details).blocker
}

/// The current branch's upstream, as `remote/branch`, when it already has the
/// commit `distance` first parents below HEAD. The `ahead` commits are those
/// the upstream lacks; on a linear chain from HEAD they are its top commits,
/// whether or not the branch is also behind, so the commit is published
/// exactly when it sits at least `ahead` steps down. `None` without an
/// upstream or a known divergence.
fn published_upstream(repo: &RepoState, distance: usize) -> Option<String> {
    let Loadable::Ready(head) = &repo.head_branch else {
        return None;
    };
    let Loadable::Ready(branches) = &repo.branches else {
        return None;
    };
    let branch = branches.iter().find(|branch| branch.name == *head)?;
    let upstream = branch.upstream.as_ref()?;
    let ahead = match (&branch.divergence, &repo.upstream_divergence) {
        (Some(divergence), _) | (None, Loadable::Ready(Some(divergence))) => divergence.ahead,
        _ => return None,
    };
    (distance >= ahead).then(|| format!("{}/{}", upstream.remote, upstream.branch))
}

/// Changes `git rebase` refuses to run over, or a status not known yet.
/// Untracked files don't count.
fn uncommitted_changes_blocker(repo: &RepoState) -> Option<&'static str> {
    let (Some(unstaged), Some(staged)) =
        (repo.worktree_status_entries(), repo.staged_status_entries())
    else {
        let failed = matches!(repo.worktree_status, Loadable::Error(_))
            || matches!(repo.staged_status, Loadable::Error(_))
            || matches!(repo.status, Loadable::Error(_));
        return Some(if failed {
            "The working tree status couldn't be loaded"
        } else {
            "Loading the working tree status…"
        });
    };
    let dirty = !staged.is_empty()
        || unstaged
            .iter()
            .any(|entry| entry.kind != FileStatusKind::Untracked);
    dirty.then_some("Commit or stash your changes to edit an older commit's message")
}

/// Whether `draft` would change the commit: not blank, and different from
/// `original` beyond the surrounding whitespace git strips anyway.
pub(in crate::view) fn commit_reword_submittable(original: &str, draft: &str) -> bool {
    reword_message_disabled_reason(original, draft).is_none()
}

const REWORD_SUBMITTING: &str = "Wait for the commit message update to finish.";
const REWORD_PAUSED: &str = "Resume or abort the paused Git operation first.";

/// What the editor says before a bare repository's `target`, a branch or
/// `HEAD`, is rewritten.
pub(in crate::view) fn bare_rewrite_warning(target: &str) -> String {
    format!(
        "This repository is bare. Updating the commit rewrites {target} here straight away, \
         and anyone who fetches from this repository gets the rewritten history."
    )
}

/// The editor's warnings, one for each thing the update rewrites for others:
/// a bare repository's own branch, and a commit its upstream already has.
fn rewrite_warnings(
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    availability: Option<&CommitRewordAvailability>,
) -> Vec<gpui::Div> {
    let warning = |selector: &'static str, text: String| {
        div()
            .debug_selector(|| selector.to_string())
            .flex()
            .items_start()
            .gap_1()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.status.warning.foreground)
            .child(
                svg_icon(
                    "icons/warning.svg",
                    theme.colors.status.warning.foreground,
                    ui_scale.px(12.0),
                )
                .flex_none()
                .mt(ui_scale.px(2.0)),
            )
            .child(div().flex_1().min_w(px(0.0)).child(text))
    };
    let Some(availability) = availability else {
        return Vec::new();
    };
    let bare = availability
        .rewrites_in_bare
        .as_deref()
        .map(|target| warning("commit_reword_bare_warning", bare_rewrite_warning(target)));
    let published = availability.published_on.as_deref().map(|upstream| {
        warning(
            "commit_reword_published_warning",
            format!(
                "This commit is already on {upstream}. Updating it rewrites published \
                 history and will need a force push."
            ),
        )
    });
    bare.into_iter().chain(published).collect()
}

fn reword_message_disabled_reason(original: &str, draft: &str) -> Option<&'static str> {
    let draft = draft.trim();
    if draft.is_empty() {
        Some("Enter a commit message.")
    } else {
        (draft == original.trim()).then_some("Change the commit message before updating.")
    }
}

impl DetailsPaneView {
    /// The shown commit's details, when they are loaded.
    fn loaded_commit_details(
        &self,
        repo_id: RepoId,
        commit_id: &CommitId,
    ) -> Option<&CommitDetails> {
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        match &repo.history_state.commit_details {
            Loadable::Ready(details) if details.id == *commit_id => Some(details),
            _ => None,
        }
    }

    fn commit_reword_availability_for(
        &self,
        repo_id: RepoId,
        commit_id: &CommitId,
    ) -> Option<CommitRewordAvailability> {
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        let details = self.loaded_commit_details(repo_id, commit_id)?;
        Some(commit_reword_availability(repo, details))
    }

    /// Discards the draft unless it belongs to `shown`, the commit the pane
    /// is showing: selecting another commit or repository ends the edit.
    pub(super) fn retain_commit_reword_for(
        &mut self,
        shown: Option<(RepoId, &CommitId)>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self
            .commit_reword
            .as_ref()
            .is_some_and(|draft| shown != Some((draft.repo_id, &draft.commit_id)))
        {
            self.dismiss_commit_reword(cx);
        }
        self.advance_commit_reword_submission(cx);
    }

    /// Only this request's terminal status releases the submitted draft.
    /// A missing record can simply mean dispatch has not reached the store.
    pub(in crate::view) fn advance_commit_reword_submission(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(draft) = self.commit_reword.as_mut() else {
            return;
        };
        let Some(submission) = draft.submitting.or_else(|| {
            draft
                .retained_request
                .map(|request_id| CommitRewordSubmission { request_id })
        }) else {
            return;
        };
        let Some(repo) = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == draft.repo_id)
        else {
            return;
        };
        let Some(request) = repo.reword.requests.get(&submission.request_id) else {
            return;
        };
        if request.status.is_pending() {
            draft.submitting = Some(submission);
            self.commit_reword_message_editor.update(cx, |editor, cx| {
                editor.set_edit_disabled_reason(Some(REWORD_SUBMITTING), cx);
            });
            return;
        }
        if request.status == gitcomet_state::model::RewordStatus::Completed {
            self.dismiss_commit_reword(cx);
        } else {
            let resumable = repo.reword.can_resume(submission.request_id);
            if !resumable {
                self.store.dispatch(Msg::DismissRewordCommit {
                    repo_id: draft.repo_id,
                    request_id: submission.request_id,
                });
            }
            draft.retained_request = resumable.then_some(submission.request_id);
            draft.submitting = None;
            self.commit_reword_message_editor.update(cx, |editor, cx| {
                editor.set_edit_disabled_reason(resumable.then_some(REWORD_PAUSED), cx);
            });
        }
    }

    fn dismiss_commit_reword(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(draft) = self.commit_reword.take()
            && let Some(request_id) = draft
                .submitting
                .map(|submission| submission.request_id)
                .or(draft.retained_request)
        {
            self.store.dispatch(Msg::DismissRewordCommit {
                repo_id: draft.repo_id,
                request_id,
            });
        }
        self.commit_reword_message_editor.update(cx, |editor, cx| {
            editor.set_read_only(false, cx);
        });
    }

    pub(super) fn commit_reword_is_editing(&self, repo_id: RepoId, commit_id: &CommitId) -> bool {
        self.commit_reword
            .as_ref()
            .is_some_and(|draft| draft.repo_id == repo_id && draft.commit_id == *commit_id)
    }

    pub(in crate::view) fn begin_commit_reword(
        &mut self,
        repo_id: RepoId,
        commit_id: &CommitId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Asked again while editing, keep the draft and just return to it.
        if self.commit_reword_is_editing(repo_id, commit_id) {
            let focus = self.commit_reword_message_editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            return;
        }
        let Some(availability) = self.commit_reword_availability_for(repo_id, commit_id) else {
            return;
        };
        if availability.blocker.is_some() {
            return;
        }
        let Some(details) = self.loaded_commit_details(repo_id, commit_id) else {
            return;
        };
        let message = details.message.clone();
        self.commit_reword = Some(CommitRewordDraft {
            repo_id,
            commit_id: commit_id.clone(),
            // As the summary/body editor shows it, so an untouched draft
            // compares equal to it.
            original: gitcomet_core::commit_message::join(&gitcomet_core::commit_message::split(
                &message,
            )),
            submittable: false,
            confirming: None,
            submitting: None,
            retained_request: None,
        });
        self.commit_reword_message_editor.update(cx, |editor, cx| {
            editor.set_read_only(false, cx);
            editor.set_text(message, cx);
        });
        self.commit_reword_scroll
            .set_offset(point(px(0.0), px(0.0)));
        let focus = self.commit_reword_message_editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Drops the draft and hands focus back to the history list, where the
    /// commit was picked.
    pub(in crate::view) fn cancel_commit_reword(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.commit_reword.is_none() {
            return;
        }
        self.dismiss_commit_reword(cx);
        self.focus_history_panel(window, cx);
        cx.notify();
    }

    /// Dispatches the reword. Success closes the draft; a failure leaves the
    /// edit in place. A published commit, and any commit in a bare repository,
    /// takes a second submit, after the first turned the button into "Confirm
    /// update". Editing the message withdraws that, and so does a change of
    /// what the warnings name.
    pub(in crate::view) fn submit_commit_reword(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let Some(draft) = self.commit_reword.as_ref() else {
            return false;
        };
        if draft.submitting.is_some()
            || draft.retained_request.is_some_and(|request_id| {
                self.state
                    .repos
                    .iter()
                    .find(|repo| repo.id == draft.repo_id)
                    .is_some_and(|repo| repo.reword.can_resume(request_id))
            })
        {
            return false;
        }
        let message = self.commit_reword_message_editor.read(cx).text(cx);
        if !commit_reword_submittable(&draft.original, &message) {
            return false;
        }
        let (repo_id, commit_id) = (draft.repo_id, draft.commit_id.clone());
        let Some(availability) = self.commit_reword_availability_for(repo_id, &commit_id) else {
            return false;
        };
        if availability.blocker.is_some() {
            return false;
        }
        let Some(draft) = self.commit_reword.as_mut() else {
            return false;
        };
        if availability.asks_to_confirm()
            && !draft
                .confirming
                .as_ref()
                .is_some_and(|asked| availability.is_confirmed_by(asked, &message))
        {
            draft.confirming = Some(availability.confirmation(&message));
            cx.notify();
            return true;
        }
        draft.confirming = None;
        if let Some(request_id) = draft.retained_request.take() {
            self.store.dispatch(Msg::DismissRewordCommit {
                repo_id,
                request_id,
            });
        }
        let request_id = gitcomet_state::model::RewordRequestId::new();
        draft.submitting = Some(CommitRewordSubmission { request_id });
        self.commit_reword_message_editor.update(cx, |editor, cx| {
            editor.set_edit_disabled_reason(Some(REWORD_SUBMITTING), cx);
        });
        self.store.dispatch(Msg::RewordCommit {
            repo_id,
            request_id,
            commit_id,
            message: message.trim().to_string(),
        });
        cx.notify();
        true
    }

    pub(in crate::view) fn handle_commit_reword_submit_shortcut(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.commit_reword.is_none()
            || !self
                .commit_reword_message_editor
                .read(cx)
                .contains_focus(window, cx)
        {
            return false;
        }
        let _ = self.submit_commit_reword(cx);
        true
    }

    /// The message block: the read-only message across the full width, or the
    /// editor while the message is being edited, which the commit card's menu
    /// opens. `availability` is `None` without a repository.
    pub(super) fn commit_details_message_section(
        &self,
        theme: AppTheme,
        repo_id: RepoId,
        details: &CommitDetails,
        availability: Option<&CommitRewordAvailability>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if self.commit_reword_is_editing(repo_id, &details.id) {
            return self.commit_reword_editor(theme, repo_id, availability, cx);
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .child(self.commit_details_message_view(theme, repo_id))
            .into_any_element()
    }

    /// The editable message with "Cancel" and "Update commit" under it, and a
    /// warning for each thing the update rewrites for others: a published
    /// commit, and a bare repository's own branch. Secondary-Enter submits
    /// and Escape cancels while the input has focus.
    fn commit_reword_editor(
        &self,
        theme: AppTheme,
        repo_id: RepoId,
        availability: Option<&CommitRewordAvailability>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ui_scale = self.ui_scale();
        let blocker =
            availability.map_or(Some("No repository"), |availability| availability.blocker);
        let rewrites_in_bare =
            availability.is_some_and(|availability| availability.rewrites_in_bare.is_some());
        let draft = self.commit_reword.as_ref();
        let text = self.commit_reword_message_editor.read(cx).text(cx);
        let text = text.as_str();
        let submitting = draft.is_some_and(|draft| draft.submitting.is_some());
        let paused = !submitting && draft.is_some_and(|draft| draft.retained_request.is_some());
        let disabled_reason = submitting
            .then_some(REWORD_SUBMITTING)
            .or(paused.then_some(REWORD_PAUSED))
            .or(blocker)
            .or_else(|| {
                draft.map_or(Some("Select a commit to edit."), |draft| {
                    reword_message_disabled_reason(&draft.original, text)
                })
            });
        let confirming = draft
            .and_then(|draft| draft.confirming.as_ref())
            .zip(availability)
            .is_some_and(|(asked, availability)| availability.is_confirmed_by(asked, text));
        let icon_color = theme.colors.accent.foreground;
        let input = div()
            .id(("commit_reword_container", repo_id.0))
            .w_full()
            .min_w(px(0.0))
            .child(self.commit_reword_message_editor.clone());
        let cancel = components::Button::new(
            "commit_reword_cancel",
            if submitting || paused {
                "Close editor"
            } else {
                "Cancel"
            },
        )
        .style(components::ButtonStyle::Outlined)
        .on_click(theme, cx, |this, _e, window, cx| {
            this.cancel_commit_reword(window, cx);
        })
        .gitcomet_tooltip_keyed(
            theme,
            if paused {
                "Close the editor; the Git operation stays paused"
            } else if submitting {
                "Close the editor; the Git operation will continue"
            } else {
                "Discard the edit"
            }
            .into(),
            vec!["Esc".into()],
        );
        let (label, style, tooltip) = if confirming {
            (
                "Confirm update",
                components::ButtonStyle::Danger,
                if rewrites_in_bare {
                    "Rewrite the commit in this bare repository, where others fetch it"
                } else {
                    "Rewrite the published commit; pushing it afterwards needs a force push"
                },
            )
        } else {
            (
                "Update commit",
                components::ButtonStyle::Filled,
                "Rewrite the commit with this message",
            )
        };
        let update = components::Button::new("commit_reword_update", label)
            .start_slot(if submitting {
                components::ButtonSlot::spinner(
                    ("commit_reword_spinner", repo_id.0),
                    icon_color,
                    ui_scale.px(14.0),
                )
            } else {
                svg_icon("icons/check.svg", icon_color, ui_scale.px(14.0)).into()
            })
            .style(style)
            .disabled_reason(disabled_reason)
            .tooltip_keyed(
                tooltip,
                vec![crate::kit::components::secondary_shortcut("Enter").into()],
            )
            .on_click(theme, cx, |this, _e, _w, cx| {
                let _ = this.submit_commit_reword(cx);
            });

        div()
            .debug_selector(|| "commit_reword_editor".to_string())
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.cancel_commit_reword(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(input)
            .when(paused, |editor| {
                editor.child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("The update is paused. Continue or abort it before editing."),
                )
            })
            .children(rewrite_warnings(theme, ui_scale, availability))
            // Its own row, so the buttons stay put as the readout grows.
            .child(self.commit_reword_message_readout.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(cancel)
                    .child(update),
            )
            .into_any_element()
    }
}
