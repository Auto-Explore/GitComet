//! The commit message form: submit gating, submission, and the commit box.

use super::*;
use crate::view::default_branch_push::{CommitSubmission, DefaultBranchPushPrompt};
use crate::view::pending_commit::PendingCommit;
use gitcomet_core::domain::short_commit_id;
use gitcomet_core::services::GitHooks;
use gitcomet_state::model::CommitPushPlan;
use gitcomet_state::model::SubmoduleParentTab;

/// The commit options a submit carries.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct CommitOptions {
    pub(super) amend: bool,
    pub(super) push_after: bool,
    pub(super) skip_hooks: bool,
}

impl CommitOptions {
    /// The commit, stashing `shelve` first when there is one, and recorded in
    /// the parent's tab with `parent_message` when there is one.
    pub(in crate::view) fn submission(
        self,
        repo_id: RepoId,
        message: String,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
        parent_message: Option<String>,
    ) -> CommitSubmission {
        let request = gitcomet_state::model::CommitRequest {
            push_plan: None,
            message,
            amend: self.amend,
            push_after_commit: self.push_after,
            hooks: GitHooks::from_skip(self.skip_hooks),
        };
        CommitSubmission {
            repo_id,
            request,
            parent_message,
            shelve,
        }
    }

    /// The commit button's label and tooltip. Skipped hooks show on the button
    /// itself, since the choice outlasts the commit it was made for.
    pub(super) fn button_text(self) -> (&'static str, &'static str) {
        match (self.amend, self.push_after, self.skip_hooks) {
            (false, false, false) => ("Commit", "Commit staged changes"),
            (false, true, false) => ("Commit & Push", "Commit staged changes and push"),
            (true, false, false) => ("Amend", "Amend the previous commit"),
            (true, true, false) => (
                "Amend & Push",
                "Amend the previous commit; published amends require explicit force push with lease",
            ),
            (false, false, true) => (
                "Commit without Hooks",
                "Commit staged changes without running the pre-commit and commit-msg hooks",
            ),
            (false, true, true) => (
                "Commit & Push without Hooks",
                "Commit staged changes and push without running the pre-commit, commit-msg and pre-push hooks",
            ),
            (true, false, true) => (
                "Amend without Hooks",
                "Amend the previous commit without running the pre-commit and commit-msg hooks",
            ),
            (true, true, true) => (
                "Amend & Push without Hooks",
                "Amend the previous commit without running the pre-commit, commit-msg and pre-push hooks; published amends require explicit force push with lease",
            ),
        }
    }
}

/// First-level submodules with uncommitted changes to tracked files, which a
/// commit in `repo` would leave behind unrecorded.
pub(in crate::view) fn submodules_left_behind(repo: &RepoState) -> Vec<std::path::PathBuf> {
    repo.submodules
        .ready()
        .into_iter()
        .flat_map(|rows| rows.iter())
        .filter(|row| !row.nested && row.sync.is_some_and(|sync| sync.has_inner_changes))
        .map(|row| row.path.clone())
        .collect()
}

/// What a submodule tab's commit form says about the parent it records in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct ParentRecord {
    pub(in crate::view) tab: SubmoduleParentTab,
    pub(in crate::view) parent_name: SharedString,
    pub(in crate::view) child_name: SharedString,
    /// The commit the parent records for the submodule now, once its
    /// submodule list has loaded.
    pub(in crate::view) recorded: Option<String>,
    /// Files staged in the parent besides the submodule; they stay staged.
    pub(in crate::view) other_staged: usize,
}

impl ParentRecord {
    fn read(state: &AppState, child: &RepoState) -> Option<Self> {
        let tab = state.submodule_parent_tab(child.id)?;
        let parent = state.repos.iter().find(|repo| repo.id == tab.parent)?;
        let recorded = parent
            .submodules
            .ready()
            .and_then(|rows| rows.iter().find(|row| !row.nested && row.path == tab.path))
            .map(|row| short_commit_id(row.recorded_head.as_ref()).to_string());
        let other_staged = parent.staged_status_entries().map_or(0, |entries| {
            entries.iter().filter(|e| e.path != tab.path).count()
        });
        Some(Self {
            parent_name: state.repo_name(parent.id).unwrap_or_default().into(),
            child_name: state.repo_name(child.id).unwrap_or_default().into(),
            recorded,
            other_staged,
            tab,
        })
    }

    /// The path and the commit it moves from, once the parent's submodule
    /// list has loaded.
    fn pointer(&self) -> String {
        match self.recorded.as_deref() {
            Some(recorded) => format!("{} {recorded} → new commit", self.tab.path.display()),
            None => format!("{} → new commit", self.tab.path.display()),
        }
    }

    fn other_staged_note(&self) -> Option<String> {
        let parent = &self.parent_name;
        match self.other_staged {
            0 => None,
            1 => Some(format!(
                "{parent} has 1 other staged file. It stays staged and out of this commit."
            )),
            count => Some(format!(
                "{parent} has {count} other staged files. They stay staged and out of this commit."
            )),
        }
    }

    fn commit_tooltip(&self, base: &str) -> String {
        format!("{base}, then record the commit in {}", self.parent_name)
    }

    fn push_tooltip(&self, base: &str) -> String {
        format!(
            "{base}: record the commit in {parent}, then push {child} first and {parent} after it",
            parent = self.parent_name,
            child = self.child_name
        )
    }

    fn waiting_note(&self, running: &str) -> String {
        format!(
            "A commit now is not recorded in {}: the commit in {running} is still being recorded and pushed.",
            self.parent_name
        )
    }
}

impl DetailsPaneView {
    /// The parent the active tab's commit form offers to record in; none for
    /// an amend, which is never recorded.
    fn form_parent_record(&self) -> Option<ParentRecord> {
        if self.commit_amend_enabled {
            return None;
        }
        ParentRecord::read(&self.state, self.active_repo()?)
    }

    /// Whether a commit in `child`'s tab is recorded in its parent: the user
    /// left recording on, and no other linked commit runs (the store would
    /// commit the submodule alone then).
    fn records_in_parent(&self, child: RepoId) -> bool {
        !self.parent_message.off.contains(&child) && self.state.linked_commit.is_none()
    }

    /// The parent message a commit in `repo_id`'s tab records with, when it
    /// records in its parent: not an amend, recording left on, and no other
    /// linked commit running. The palette's Commit asks this too.
    pub(in crate::view) fn parent_message_for(
        &self,
        repo_id: RepoId,
        amend: bool,
        cx: &gpui::App,
    ) -> Option<String> {
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        (!amend
            && self.records_in_parent(repo_id)
            && ParentRecord::read(&self.state, repo).is_some())
        .then(|| self.parent_message.input.read(cx).text().trim().to_string())
    }

    fn commit_form_disabled_reason(&self, message: &str) -> Option<&'static str> {
        let Some(repo) = self.active_repo() else {
            return Some(OPEN_REPO_REASON);
        };
        if repo.is_bare() {
            return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
        }
        commit_disabled_reason(
            repo,
            self.pending_commits.contains_key(&repo.id),
            self.commit_amend_enabled,
            message,
        )
    }

    pub(super) fn can_submit_commit(&self, message: &str) -> bool {
        self.commit_form_disabled_reason(message).is_none()
    }

    /// Commits, or first asks about the submodule changes the commit would
    /// leave behind. The question opens deferred: the commit shortcut runs
    /// inside the root view's update.
    fn submit_commit(
        &mut self,
        push_after_commit: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let message = self.commit_message_editor.read(cx).text(cx);
        if !self.can_submit_commit(&message) {
            return false;
        }
        let submodules = submodules_left_behind(repo);
        if self.commit_amend_enabled || submodules.is_empty() {
            return self.request_commit(push_after_commit, None, window, cx);
        }
        let prompt =
            SubmoduleLeaveBehindPrompt::new(repo.id, submodules, &message, push_after_commit, None);
        self.open_popover_centered(PopoverKind::SubmoduleLeaveBehindConfirm(prompt), window, cx);
        false
    }

    /// Commits `repo_id` as the leave-behind prompt answered, stashing
    /// `shelve` first. The answer was about that tab's commit, so it commits
    /// nothing once another tab is active.
    pub(in crate::view) fn commit_past_submodule_guard(
        &mut self,
        repo_id: RepoId,
        push_after_commit: bool,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.active_repo_id() == Some(repo_id)
            && self.request_commit(push_after_commit, shelve, window, cx)
    }

    fn commit_submission(
        &self,
        push_after_commit: bool,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
        cx: &gpui::App,
    ) -> Option<CommitSubmission> {
        let repo_id = self.active_repo_id()?;
        let message = self.commit_message_editor.read(cx).text(cx);
        if !self.can_submit_commit(&message) {
            return None;
        }
        let options = self.commit_options(push_after_commit);
        let parent_message = self.parent_message_for(repo_id, options.amend, cx);
        let linked = parent_message.is_some();
        let mut submission =
            options.submission(repo_id, message.trim().to_owned(), shelve, parent_message);
        if push_after_commit {
            submission.request.push_plan = Some(Arc::new(CommitPushPlan::capture(
                &self.state,
                repo_id,
                linked,
            )?));
        }
        Some(submission)
    }

    fn request_commit(
        &mut self,
        push_after_commit: bool,
        shelve: Option<gitcomet_state::model::SubmoduleShelve>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(submission) = self.commit_submission(push_after_commit, shelve, cx) else {
            return false;
        };
        if push_after_commit && !submission.matches_repository(&self.store.snapshot()) {
            let pane = cx.entity();
            cx.defer(move |cx| {
                pane.update(cx, |pane, cx| {
                    pane.push_toast(
                        components::ToastKind::Warning,
                        "The branch or destination changed. Review Commit & Push and try again.",
                        cx,
                    );
                });
            });
            return false;
        }
        if submission.needs_confirmation() {
            self.open_popover_centered(
                PopoverKind::DefaultBranchPushConfirm {
                    repo_id: submission.repo_id,
                    prompt: Arc::new(DefaultBranchPushPrompt::Commit(submission)),
                },
                window,
                cx,
            );
            return false;
        }
        self.dispatch_commit(submission, cx);
        true
    }

    pub(in crate::view) fn confirm_commit_push(
        &mut self,
        submission: &CommitSubmission,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self
            .commit_submission(true, submission.shelve.clone(), cx)
            .as_ref()
            != Some(submission)
            || !submission.matches_repository(&self.store.snapshot())
        {
            return false;
        }
        let mut submission = submission.clone();
        let Some(plan) = &mut submission.request.push_plan else {
            return false;
        };
        Arc::make_mut(plan).confirm();
        self.dispatch_commit(submission, cx);
        true
    }

    fn dispatch_commit(&mut self, submission: CommitSubmission, cx: &mut gpui::Context<Self>) {
        let repo_id = submission.repo_id;
        let mut pending = PendingCommit::new(
            &self.state,
            repo_id,
            submission.request.amend,
            submission.request.message.clone().into(),
        );
        pending.parent_message = submission.parent_message.clone().map(SharedString::from);
        self.pending_commits.insert(repo_id, pending);
        self.store.dispatch(submission.into_message());
        cx.notify();
    }

    fn commit_options(&self, push_after: bool) -> CommitOptions {
        CommitOptions {
            amend: self.commit_amend_enabled,
            push_after,
            skip_hooks: self.commit_skip_hooks_enabled,
        }
    }

    pub(in crate::view) fn handle_commit_submit_shortcut(
        &mut self,
        push_after_commit: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !push_after_commit && self.handle_commit_reword_submit_shortcut(window, cx) {
            return true;
        }
        // The parent message box belongs to the same form and commits too.
        let focused = self
            .commit_message_editor
            .read(cx)
            .contains_focus(window, cx)
            || self
                .parent_message
                .input
                .read(cx)
                .focus_handle()
                .is_focused(window);
        if !focused {
            return false;
        }

        let _ = self.submit_commit(push_after_commit, window, cx);
        true
    }

    /// Opens the menu of earlier commit messages.
    fn previous_messages_button(
        &self,
        theme: AppTheme,
        scaled_px: impl Fn(f32) -> Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let invoker: SharedString = "previous_commit_messages".into();
        let open = self
            .active_context_menu_invoker
            .as_ref()
            .is_some_and(|id| id.as_ref() == invoker.as_ref());
        let icon_color = if open {
            theme.colors.accent.foreground
        } else {
            theme.colors.foreground.secondary
        };
        components::Button::new("previous_commit_messages", "")
            .start_slot(
                svg_icon("icons/history.svg", icon_color, scaled_px(14.0))
                    .debug_selector(|| "previous_commit_messages_icon".to_string()),
            )
            .open(open)
            .disabled_when(self.active_repo_id().is_none(), OPEN_REPO_REASON)
            .tooltip("Previous commit messages")
            .on_click(theme, cx, move |this, e, window, cx| {
                let Some(repo_id) = this.active_repo_id() else {
                    return;
                };

                this.open_popover_at(
                    (PopoverKind::PreviousCommitMessagesMenu { repo_id })
                        .invoked_by(invoker.clone()),
                    e.position(),
                    window,
                    cx,
                );
            })
            .debug_selector(|| "previous_commit_messages_button".to_string())
    }

    pub(in crate::view) fn commit_box(&mut self, cx: &mut gpui::Context<Self>) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let commit_in_flight = self
            .active_repo()
            .is_some_and(|repo| repo.commit_in_flight > 0);
        let disabled_reason =
            self.commit_form_disabled_reason(&self.commit_message_editor.read(cx).text(cx));
        let repo_key = self.active_repo_id().map(|id| id.0).unwrap_or(0);
        let icon_color = theme.colors.accent.foreground;
        let icon = |path: &'static str| svg_icon(path, icon_color, scaled_px(14.0));
        let spinner = |id: (&'static str, u64)| {
            components::ButtonSlot::spinner(id, icon_color, scaled_px(14.0))
        };
        let options = self.commit_options(false);
        let amend = options.amend;
        let (commit_label, commit_tooltip) = options.button_text();
        let (push_label, push_tooltip) = self.commit_options(true).button_text();
        // Looked up once for the toggle, the parent message and the tooltips.
        let parent_record = self.form_parent_record();
        let child = self.active_repo_id();
        let record_on = child.is_some_and(|child| !self.parent_message.off.contains(&child));
        let recording = parent_record
            .as_ref()
            .filter(|_| child.is_some_and(|child| self.records_in_parent(child)));
        let (commit_tooltip, push_tooltip): (SharedString, SharedString) = match recording {
            Some(record) => (
                record.commit_tooltip(commit_tooltip).into(),
                record.push_tooltip(push_tooltip).into(),
            ),
            None => (commit_tooltip.into(), push_tooltip.into()),
        };
        let commit_message = div()
            .id(("commit_message_container", repo_key))
            .w_full()
            .min_w(px(0.0))
            .child(self.commit_message_editor.clone());
        let start_slot =
            |id: &'static str, icon_selector: &'static str| -> components::ButtonSlot {
                if commit_in_flight {
                    spinner((id, repo_key))
                } else {
                    icon("icons/check.svg")
                        .debug_selector(move || icon_selector.to_string())
                        .into()
                }
            };
        let commit = components::Button::new("commit", commit_label)
            .start_slot(start_slot("commit_spinner", "commit_button_icon"))
            .disabled_reason(disabled_reason)
            .tooltip_keyed(
                commit_tooltip,
                vec![components::secondary_shortcut("Enter").into()],
            )
            .on_click(theme, cx, |this, _e, window, cx| {
                let _ = this.submit_commit(false, window, cx);
            })
            .debug_selector(|| "commit_button".to_string());
        let commit_and_push = components::Button::new("commit_and_push", push_label)
            .start_slot(start_slot(
                "commit_push_spinner",
                "commit_and_push_button_icon",
            ))
            .disabled_reason(disabled_reason)
            .tooltip_keyed(
                push_tooltip,
                vec![components::secondary_shortcut("Shift+Enter").into()],
            )
            .on_click(theme, cx, |this, _e, window, cx| {
                let _ = this.submit_commit(true, window, cx);
            })
            .debug_selector(|| "commit_and_push_button".to_string());
        // The frame and raised fill the old split Commit button used.
        let framed = |frame_selector: &'static str, button: gpui::Stateful<gpui::Div>| {
            components::filled_action_frame(
                theme,
                crate::ui_scale::UiScale::from_percent(ui_scale_percent)
                    .with_appearance(theme.metrics),
            )
            .flex_1()
            .debug_selector(move || frame_selector.to_string())
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .w_full()
                    .rounded(px(theme.radii.control))
                    .bg(theme.colors.surface.raised)
                    .overflow_hidden()
                    // The whole frame is the click target, not just the label.
                    .child(button.flex_1()),
            )
        };
        let amend_disabled_reason = self.amend_toggle_disabled_reason();
        let amend_toggle = commit_checkbox(
            theme,
            scaled_px,
            "commit_amend_toggle",
            "Amend previous commit".into(),
            amend,
            amend_disabled_reason.is_some(),
        )
        .when_some(amend_disabled_reason, |d, reason| {
            d.gitcomet_tooltip(theme, reason.into())
        })
        .on_activate(
            amend_disabled_reason.is_some(),
            components::ControlActivation::Action,
            cx.listener(|this, e: &ClickEvent, _w, cx| {
                if e.standard_click() {
                    this.toggle_commit_amend(cx);
                }
            }),
        );
        let skip_hooks_toggle = commit_checkbox(
            theme,
            scaled_px,
            "commit_skip_hooks_toggle",
            "Skip hooks".into(),
            options.skip_hooks,
            false,
        )
        .on_activate(
            false,
            components::ControlActivation::Action,
            cx.listener(|this, e: &ClickEvent, _w, cx| {
                if e.standard_click() {
                    this.toggle_commit_skip_hooks(cx);
                }
            }),
        )
        .gitcomet_tooltip(
            theme,
            "Skip the pre-commit, commit-msg and pre-push hooks until this window closes".into(),
        );
        let parent_card = parent_record
            .zip(child)
            .map(|(record, child)| self.parent_message_card(record, child, record_on, cx));
        let message_card = div()
            .flex()
            .flex_col()
            .w_full()
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.panel))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme.colors.stroke.subtle)
                    .child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(theme.ui_text(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.colors.foreground.primary)
                            .child("Commit Message"),
                    )
                    .child(self.commit_message_readout.clone()),
            )
            .child(div().px_3().py_2().child(commit_message));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(message_card)
            .children(self.commit_author_line(amend, theme, cx))
            .when_some(parent_card, |form, card| form.child(card))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x_3()
                            .gap_y_1()
                            .child(amend_toggle)
                            .child(skip_hooks_toggle),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(self.extension_commit_items.iter().cloned())
                            .child(self.previous_messages_button(theme, scaled_px, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(framed("commit_button_frame", commit))
                    .child(framed("commit_and_push_button_frame", commit_and_push)),
            )
    }

    /// The parent's recording commit under the commit message, headed by
    /// its on/off toggle for `child`. While on: what it records, its message (the
    /// placeholder is the default) and the parent's other staged files; while
    /// another linked commit runs, why this one is not recorded instead.
    fn parent_message_card(
        &mut self,
        record: ParentRecord,
        child: RepoId,
        on: bool,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(crate::ui_scale::current(cx).percent);
        let toggle = commit_checkbox(
            theme,
            scaled_px,
            "record_in_parent_toggle",
            format!("Record in {}", record.parent_name).into(),
            on,
            false,
        )
        .on_activate(
            false,
            components::ControlActivation::Action,
            cx.listener(move |this, e: &ClickEvent, _w, cx| {
                if e.standard_click() {
                    if !this.parent_message.off.remove(&child) {
                        this.parent_message.off.insert(child);
                    }
                    cx.notify();
                }
            }),
        )
        .gitcomet_tooltip(
            theme,
            format!(
                "Commit the new {} commit in {} too, leaving its other staged files staged",
                record.child_name, record.parent_name
            )
            .into(),
        );
        let note = |selector: &'static str, text: String| {
            div()
                .debug_selector(move || selector.to_string())
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
        };
        let running = self
            .state
            .linked_commit
            .as_ref()
            .map(|running| self.state.repo_name(running.child).unwrap_or_default());
        let body = match (on, running) {
            (false, _) => None,
            (true, Some(running)) => Some(div().px_3().py_2().child(note(
                "record_in_parent_waiting",
                record.waiting_note(&running),
            ))),
            (true, None) => {
                let commit_message = self.commit_message_editor.read(cx).text(cx);
                let placeholder = gitcomet_state::model::default_parent_message(
                    &record.tab.path,
                    &commit_message,
                );
                self.parent_message
                    .input
                    .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
                Some(
                    div()
                        .debug_selector(|| "record_in_parent_message".to_string())
                        .px_3()
                        .py_2()
                        .child(self.parent_message.input.clone())
                        .when_some(record.other_staged_note(), |body, text| {
                            body.child(div().pt_1().child(note("record_in_parent_note", text)))
                        }),
                )
            }
        };
        let pointer = body.is_some().then(|| {
            div()
                .debug_selector(|| "record_in_parent_pointer".to_string())
                .min_w(px(0.0))
                .truncate()
                .text_size(theme.ui_text(12.0))
                .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                .text_color(theme.colors.foreground.secondary)
                .child(record.pointer())
        });
        div()
            .debug_selector(|| "record_in_parent_card".to_string())
            .flex()
            .flex_col()
            .w_full()
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.panel))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .when(body.is_some(), |header| {
                        header.border_b_1().border_color(theme.colors.stroke.subtle)
                    })
                    .child(toggle.flex_none())
                    .when_some(pointer, |header, pointer| header.child(pointer)),
            )
            .when_some(body, |card, body| card.child(body))
    }
}

/// A labelled checkbox of the commit form's option row.
fn commit_checkbox(
    theme: AppTheme,
    scaled_px: impl Fn(f32) -> Pixels,
    id: &'static str,
    label: SharedString,
    on: bool,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let accent = theme.disabled_color_if(disabled, theme.colors.accent.foreground);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .gap_2()
        .when(!disabled, |d| d.cursor_pointer())
        .child(
            div()
                .size(scaled_px(14.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme.radii.control.min(4.0)))
                .border_1()
                .border_color(if on {
                    accent
                } else {
                    theme.disabled_color_if(disabled, theme.colors.stroke.default)
                })
                .when(on, |d| d.bg(accent))
                .when(on, |d| {
                    d.child(svg_icon(
                        "icons/check.svg",
                        theme.colors.surface.canvas,
                        scaled_px(10.0),
                    ))
                }),
        )
        .child(
            div()
                .text_size(theme.ui_text(13.0))
                .text_color(theme.disabled_color_if(disabled, theme.colors.foreground.primary))
                .child(label),
        )
}
