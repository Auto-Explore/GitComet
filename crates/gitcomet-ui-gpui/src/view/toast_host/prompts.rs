//! Notifications that ask the user something and wait for the answer: they
//! never expire, have no close button and are never pushed out of view.

use super::*;
use crate::kit::focus_order::TabScopeExt as _;
use crate::view::worktree_checkouts::STALE_WORKTREE_STATUS;
use gitcomet_core::error::WorktreeRemovalBlocker;
use gitcomet_state::model::{ForceDeleteBranchPrompt, ForceRemoveWorktreePrompt};

/// What a prompt toast's buttons ask the root view to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum PromptToastAction {
    SubmitAuth,
    CancelAuth,
    ConfirmAnnexRemote {
        repo_id: RepoId,
        name: String,
        id: String,
    },
    /// "Not my location": ask whether to remove the remote instead.
    RejectAnnexRemote {
        repo_id: RepoId,
        name: String,
    },
    RemoveAnnexRemote {
        repo_id: RepoId,
        name: String,
    },
    /// Back from the removal question to the first one.
    KeepAnnexRemote,
    AnnexRemoteLater {
        repo_id: RepoId,
        name: String,
        configuration: String,
    },
    ReportStartupCrash,
    DismissStartupCrash,
    ForceDeleteBranch(ForceDeleteBranchPrompt),
    DismissForceDeleteBranch(ForceDeleteBranchPrompt),
    ForceRemoveWorktree(ForceRemoveWorktreePrompt),
    DismissForceRemoveWorktree(ForceRemoveWorktreePrompt),
    /// Open the checklist of the repositories found inside `repo_id`.
    ChooseNestedRepos {
        repo_id: RepoId,
    },
    NestedReposNotNow {
        repo_id: RepoId,
        revision: u64,
    },
    NestedReposNeverAsk {
        repo_id: RepoId,
        revision: u64,
    },
}

impl PromptToastAction {
    /// Answers that open a dialog, so the root view needs its window.
    pub(in crate::view) fn needs_window(&self) -> bool {
        matches!(self, Self::ChooseNestedRepos { .. })
    }
}

/// A question the user has to answer before something can go on.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) enum PromptToast {
    Auth(AuthPromptToast),
    AnnexRemoteCheck(AnnexRemoteCheckToast),
    StartupCrashReport(StartupCrashReportToast),
    ForceDeleteBranch(ForceDeleteBranchToast),
    ForceRemoveWorktree(ForceRemoveWorktreeToast),
    NestedRepos(NestedReposToast),
}

/// A credential, passphrase, PIN or host key git is waiting for.
#[derive(Clone)]
pub(in crate::view) struct AuthPromptToast {
    pub(in crate::view) generation: u64,
    pub(in crate::view) title: &'static str,
    pub(in crate::view) subtitle: &'static str,
    /// Shown only when the prompt asks for a username.
    pub(in crate::view) username_input: Option<Entity<components::TextInput>>,
    pub(in crate::view) secret_input: Entity<components::TextInput>,
    pub(in crate::view) tab_scope: crate::kit::focus_order::TabScope,
    pub(in crate::view) is_host_verification: bool,
    pub(in crate::view) is_validating: bool,
    pub(in crate::view) error: Option<String>,
    pub(in crate::view) details: String,
}

impl std::fmt::Debug for AuthPromptToast {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthPromptToast")
            .field("generation", &self.generation)
            .field("title", &self.title)
            .field("is_validating", &self.is_validating)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// The tab scope belongs to the view and never changes, so it takes no part.
impl PartialEq for AuthPromptToast {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.title == other.title
            && self.subtitle == other.subtitle
            && self.username_input == other.username_input
            && self.secret_input == other.secret_input
            && self.is_host_verification == other.is_host_verification
            && self.is_validating == other.is_validating
            && self.error == other.error
            && self.details == other.details
    }
}

/// A special remote someone else configured, which git-annex will not use
/// until the user confirms its location.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct AnnexRemoteCheckToast {
    pub(in crate::view) repo_id: RepoId,
    pub(in crate::view) name: String,
    pub(in crate::view) id: String,
    pub(in crate::view) configuration: String,
    /// The user said it is not their location: offer to remove it.
    pub(in crate::view) rejecting: bool,
}

/// Repositories found inside the active repository's working folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct NestedReposToast {
    pub(in crate::view) repo_id: RepoId,
    pub(in crate::view) revision: u64,
    pub(in crate::view) parent_name: SharedString,
    pub(in crate::view) count: usize,
    pub(in crate::view) truncated: bool,
    /// The scan ran after opening, so the user may turn it off.
    pub(in crate::view) offer_never: bool,
}

/// The previous session ended in a crash; offer to report it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct StartupCrashReportToast {
    pub(in crate::view) summary: String,
    pub(in crate::view) can_report: bool,
}

/// Display one argument even when the target contains shell metacharacters.
fn quoted_target(target: &str) -> std::borrow::Cow<'_, str> {
    shlex::try_quote(target).unwrap_or_else(|_| target.into())
}

/// Git refused to delete a branch that is not fully merged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct ForceDeleteBranchToast {
    pub(in crate::view) prompt: ForceDeleteBranchPrompt,
    /// Folder name, or a path when open repositories share a name.
    pub(in crate::view) repository: SharedString,
}

impl ForceDeleteBranchToast {
    /// What Git refused, why, and what forcing it loses.
    pub(in crate::view) fn lead(&self) -> String {
        format!(
            "Git did not delete \u{201c}{}\u{201d} in {}: it is not fully merged. \
             Deleting it anyway can lose its commits.",
            self.prompt.name, self.repository
        )
    }

    pub(in crate::view) fn command(&self) -> String {
        format!("git branch -D {}", quoted_target(&self.prompt.name))
    }
}

/// Git refused a plain worktree removal that `--force` would carry out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct ForceRemoveWorktreeToast {
    pub(in crate::view) prompt: ForceRemoveWorktreePrompt,
    /// Folder name, or a path when open repositories share a name.
    pub(in crate::view) repository: SharedString,
    /// Removal waits for a fresh status scan of the worktree.
    pub(in crate::view) status_is_stale: bool,
}

impl ForceRemoveWorktreeToast {
    pub(in crate::view) fn title(&self) -> &'static str {
        if self.prompt.delete_branch.is_some() {
            "Delete worktree and branch anyway?"
        } else {
            "Delete worktree anyway?"
        }
    }

    /// What Git refused, why, and what forcing it loses.
    pub(in crate::view) fn lead(&self) -> String {
        let why = match self.prompt.blocker {
            WorktreeRemovalBlocker::Changes => {
                "it has modified or untracked files, which are lost if you delete it anyway."
            }
            WorktreeRemovalBlocker::Submodules => {
                "it has initialized submodules. Deleting it anyway loses its uncommitted \
                 changes and any submodule commits that exist only in it."
            }
        };
        let lead = format!(
            "Git did not remove this worktree of {}: {why}",
            self.repository
        );
        match self.prompt.delete_branch.as_ref() {
            Some(branch) => format!(
                "{lead} Git then tries to delete the local branch \u{201c}{branch}\u{201d} \
                 without forcing it."
            ),
            None => lead,
        }
    }

    /// The worktree's folder as people read it.
    pub(in crate::view) fn shown_path(&self) -> SharedString {
        path_display::home_relative_display(&self.prompt.path)
    }

    pub(in crate::view) fn command(&self) -> String {
        format!(
            "git worktree remove --force {}",
            quoted_target(&self.prompt.path.to_string_lossy())
        )
    }
}

impl PromptToast {
    /// Every force offer's title asks "Delete … anyway?".
    pub(in crate::view) const FORCE_CONFIRM_LABEL: &'static str = "Delete anyway";

    /// Stable while the same question is up, so its entrance plays once.
    fn animation_key(&self) -> (&'static str, u64) {
        match self {
            Self::Auth(prompt) => ("prompt_toast_auth", prompt.generation),
            Self::AnnexRemoteCheck(check) => ("prompt_toast_annex", check.repo_id.0),
            Self::StartupCrashReport(_) => ("prompt_toast_crash", 0),
            Self::ForceDeleteBranch(offer) => {
                ("prompt_toast_force_delete_branch", offer.prompt.generation)
            }
            Self::ForceRemoveWorktree(offer) => (
                "prompt_toast_force_remove_worktree",
                offer.prompt.generation,
            ),
            Self::NestedRepos(notice) => ("prompt_toast_nested_repos", notice.revision),
        }
    }

    /// A delete git refused, which can be forced.
    fn is_force_offer(&self) -> bool {
        matches!(
            self,
            Self::ForceDeleteBranch(_) | Self::ForceRemoveWorktree(_)
        )
    }

    /// Several force offers can be up at once, so theirs name the offer.
    fn card_id(&self) -> SharedString {
        match self {
            Self::Auth(_) => "auth_prompt_toast".into(),
            Self::AnnexRemoteCheck(_) => "annex_remote_check".into(),
            Self::StartupCrashReport(_) => "startup_crash_report".into(),
            Self::ForceDeleteBranch(offer) => {
                format!("force_delete_branch_toast_{}", offer.prompt.generation).into()
            }
            Self::ForceRemoveWorktree(offer) => {
                format!("force_remove_worktree_toast_{}", offer.prompt.generation).into()
            }
            Self::NestedRepos(_) => "nested_repos_notice".into(),
        }
    }

    fn kind(&self) -> components::ToastKind {
        match self {
            Self::Auth(prompt) if prompt.error.is_some() => components::ToastKind::Error,
            Self::ForceDeleteBranch(_) | Self::ForceRemoveWorktree(_) => {
                components::ToastKind::Error
            }
            Self::Auth(_) | Self::AnnexRemoteCheck(_) | Self::StartupCrashReport(_) => {
                components::ToastKind::Warning
            }
            Self::NestedRepos(_) => components::ToastKind::Success,
        }
    }
}

/// The open questions, and what drawing them keeps between frames.
#[derive(Default)]
pub(super) struct PromptStack {
    toasts: Vec<PromptToast>,
    offer_scroll: ScrollHandle,
    /// The offer, by its place among the offers, to bring into view.
    reveal_offer: std::cell::Cell<Option<usize>>,
}

impl PromptStack {
    pub(super) fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }
}

impl ToastHost {
    pub(in crate::view) fn sync_prompts(
        &mut self,
        next: Vec<PromptToast>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.prompts.toasts == next {
            return;
        }
        let shown = &self.prompts.toasts;
        let added = next
            .iter()
            .filter(|prompt| prompt.is_force_offer())
            .enumerate()
            .filter(|(_, offer)| {
                !shown
                    .iter()
                    .any(|old| old.animation_key() == offer.animation_key())
            })
            .last();
        // A new offer may land outside the part of the stack in view.
        if let Some((ix, _)) = added {
            self.prompts.reveal_offer.set(Some(ix));
        }
        self.prompts.toasts = next;
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::view) fn prompts_for_tests(&self) -> &[PromptToast] {
        &self.prompts.toasts
    }

    #[cfg(test)]
    pub(in crate::view) fn offer_scroll_for_tests(&self) -> &ScrollHandle {
        &self.prompts.offer_scroll
    }

    /// One line of an offer, cut to the card's width. Hovering a cut line
    /// shows all of it.
    fn offer_line(
        &self,
        selector: String,
        line: components::TruncatedText,
        cx: &gpui::Context<Self>,
    ) -> gpui::Div {
        let line = line.id(SharedString::from(selector.clone()));
        let line = match self.tooltip_host.clone() {
            Some(tooltip_host) => line.full_text_tooltip(tooltip_host),
            None => line,
        };
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .min_w_0()
            .child(line.render(cx))
    }

    /// The Git command that carries an offer out.
    fn offer_command(
        &self,
        selector: String,
        command: String,
        theme: AppTheme,
        cx: &gpui::Context<Self>,
    ) -> gpui::Div {
        let line = components::TruncatedText::new(command, theme.ui_text(12.0))
            .font_family(UI_MONOSPACE_FONT_FAMILY)
            .text_color(theme.colors.foreground.secondary);
        self.offer_line(selector, line, cx)
    }

    fn prompt_button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: components::ButtonStyle,
        action: PromptToastAction,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.prompt_button_disabled(id, label, style, None, action, theme, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn prompt_button_disabled(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: components::ButtonStyle,
        disabled_reason: Option<&'static str>,
        action: PromptToastAction,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let root_view = self.root_view.clone();
        components::Button::new(id, label.into())
            .style(style)
            .disabled_reason(disabled_reason)
            .on_click(theme, cx, move |_this, _e, window, cx| {
                // Deferred: answering may push a toast onto this host, which
                // is still borrowed for the click.
                root_view.defer_window_request(
                    RootRequest::PromptToast(action.clone()),
                    window,
                    cx,
                );
            })
    }

    /// Every open question, kept below the main window's title and action
    /// bars. The force offers scroll above the other prompts, which always
    /// stay in view.
    pub(super) fn render_prompt_toasts(
        &self,
        max_width: Pixels,
        max_height: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if self.prompts.is_empty() {
            return None;
        }
        let bars = if self.root_view.is_some() {
            crate::kit::window_chrome::TITLE_BAR_HEIGHT + action_bar_height(cx)
        } else {
            px(0.0)
        };
        let max_height = (max_height - bars).max(px(0.0));
        let gap = crate::ui_scale::scaler(crate::ui_scale::current(cx).percent)(12.0);
        let (offers, others): (Vec<_>, Vec<_>) = self
            .prompts
            .toasts
            .clone()
            .into_iter()
            .partition(PromptToast::is_force_offer);
        let mut render = |prompts: Vec<PromptToast>| {
            prompts
                .iter()
                .map(|prompt| self.render_prompt_toast(prompt, max_width, cx))
                .collect::<Vec<_>>()
        };
        let offers = render(offers);
        let others = render(others);
        let column = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_col()
                .items_start()
                .gap(gap)
        };
        let scroll = self.prompts.offer_scroll.clone();
        if let Some(ix) = self.prompts.reveal_offer.get() {
            scroll.scroll_to_item(ix);
            // gpui drops the request in the scroll area's first frame, so it
            // is made again until a frame has laid the offer out.
            if scroll.children_count() > ix {
                self.prompts.reveal_offer.set(None);
            }
        }
        let offers = (!offers.is_empty()).then(|| {
            let list = restrict_scroll_to_vertical_axis(
                column("force_offer_toasts")
                    .min_h_0()
                    .pr(components::Scrollbar::visible_gutter(
                        &scroll,
                        components::ScrollbarAxis::Vertical,
                    ))
                    .track_scroll(&scroll)
                    .overflow_y_scroll(),
            )
            .children(offers);
            let scrollbar = components::Scrollbar::new("force_offer_scrollbar", scroll)
                .render(AppTheme::current(cx));
            div()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .child(list)
                .child(scrollbar)
        });
        Some(
            column("prompt_toasts")
                .max_h(max_height)
                // The stack occludes the root's pointer tracking, so the
                // tooltip host would open a cut line's tooltip wherever the
                // pointer last was outside the stack.
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _window, cx| {
                    if let Some(tooltip_host) = this.tooltip_host.as_ref() {
                        let _ =
                            tooltip_host.update(cx, |host, cx| host.on_mouse_moved(e.position, cx));
                    }
                }))
                .children(offers)
                .children(others)
                .into_any_element(),
        )
    }

    fn render_prompt_toast(
        &self,
        prompt: &PromptToast,
        max_width: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let ui_scale = crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let body = match prompt {
            PromptToast::Auth(prompt) => {
                self.render_auth_prompt(prompt, theme, ui_scale_percent, cx)
            }
            PromptToast::AnnexRemoteCheck(check) => {
                self.render_annex_remote_check(check, theme, ui_scale_percent, cx)
            }
            PromptToast::StartupCrashReport(report) => {
                self.render_startup_crash_report(report, theme, cx)
            }
            PromptToast::ForceDeleteBranch(offer) => {
                self.render_force_delete_branch(offer, theme, ui_scale_percent, cx)
            }
            PromptToast::ForceRemoveWorktree(offer) => {
                self.render_force_remove_worktree(offer, theme, ui_scale_percent, cx)
            }
            PromptToast::NestedRepos(notice) => {
                self.render_nested_repos(notice, theme, ui_scale_percent, cx)
            }
        };
        let id = prompt.card_id();
        let selector = id.clone();
        // No close button, so the card needs no room kept for one.
        let card = components::toast(theme, ui_scale_percent, prompt.kind(), body)
            .pr(ui_scale.px(14.0))
            .max_w(max_width);
        div()
            .id(id)
            .debug_selector(move || selector.to_string())
            .relative()
            .flex_none()
            .child(card)
            .with_animation(
                prompt.animation_key(),
                Animation::new(toast_fade_in_duration()).with_easing(gpui::quadratic),
                |card, delta| {
                    card.opacity(delta)
                        .relative()
                        .left(px(-(1.0 - delta) * TOAST_SLIDE_PX))
                },
            )
            .into_any_element()
    }

    fn render_auth_prompt(
        &self,
        prompt: &AuthPromptToast,
        theme: AppTheme,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let lock = prompt
            .is_validating
            .then_some("Wait for authentication to finish.");
        let confirm = self.prompt_button_disabled(
            "auth_prompt_confirm",
            if prompt.is_validating {
                "Checking…"
            } else {
                "Confirm"
            },
            components::ButtonStyle::Filled,
            lock,
            PromptToastAction::SubmitAuth,
            theme,
            cx,
        );
        let cancel = self.prompt_button(
            "auth_prompt_cancel",
            "Cancel",
            components::ButtonStyle::Outlined,
            PromptToastAction::CancelAuth,
            theme,
            cx,
        );
        prompt_form(theme, prompt.title, prompt.subtitle)
            .tab_scope(&prompt.tab_scope)
            .when_some(prompt.username_input.clone(), |this, input| {
                this.child(input)
            })
            .child(prompt.secret_input.clone())
            .when(prompt.is_host_verification, |this| {
                this.child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Use Cancel if you do not trust this host."),
                )
            })
            .when_some(prompt.error.clone(), |this, error| {
                this.child(
                    div()
                        .id("auth_prompt_error")
                        .debug_selector(|| "auth_prompt_error".to_string())
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.status.danger.foreground)
                        .child(error),
                )
            })
            .when(!prompt.details.trim().is_empty(), |this| {
                this.child(prompt_details(
                    theme,
                    ui_scale_percent,
                    "auth_prompt_details_scroll",
                    prompt.details.clone(),
                ))
            })
            .child(prompt_buttons(ui_scale_percent, [confirm, cancel]))
    }

    fn render_annex_remote_check(
        &self,
        check: &AnnexRemoteCheckToast,
        theme: AppTheme,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let repo_id = check.repo_id;
        if check.rejecting {
            let remove = self.prompt_button(
                "annex_remote_check_remove",
                "Remove remote and its settings",
                components::ButtonStyle::Danger,
                PromptToastAction::RemoveAnnexRemote {
                    repo_id,
                    name: check.name.clone(),
                },
                theme,
                cx,
            );
            let back = self.prompt_button(
                "annex_remote_check_back",
                "Back",
                components::ButtonStyle::Outlined,
                PromptToastAction::KeepAnnexRemote,
                theme,
                cx,
            );
            return prompt_form(
                theme,
                format!("Remove special remote \u{201c}{}\u{201d}?", check.name),
                "If you do not recognise its location, someone else may have set it up. \
                 Git pushes to every remote stay blocked while it exists.",
            )
            .child(prompt_details(
                theme,
                ui_scale_percent,
                "annex_remote_check_details",
                "No annexed files have moved to or from it. Branches fetched from it, \
                 the git-annex branch among them, may need cleaning up.",
            ))
            .child(prompt_buttons(ui_scale_percent, [remove, back]));
        }
        let confirm = self.prompt_button(
            "annex_remote_check_confirm",
            "Confirm location",
            components::ButtonStyle::Filled,
            PromptToastAction::ConfirmAnnexRemote {
                repo_id,
                name: check.name.clone(),
                id: check.id.clone(),
            },
            theme,
            cx,
        );
        let not_mine = self.prompt_button(
            "annex_remote_check_not_mine",
            "Not my location",
            components::ButtonStyle::Outlined,
            PromptToastAction::RejectAnnexRemote {
                repo_id,
                name: check.name.clone(),
            },
            theme,
            cx,
        );
        let later = self.prompt_button(
            "annex_remote_check_later",
            "Later",
            components::ButtonStyle::Outlined,
            PromptToastAction::AnnexRemoteLater {
                repo_id,
                name: check.name.clone(),
                configuration: check.configuration.clone(),
            },
            theme,
            cx,
        );
        let configuration = if check.configuration.is_empty() {
            "git-annex shows no settings for this remote.".to_string()
        } else {
            check.configuration.clone()
        };
        prompt_form(
            theme,
            format!("Confirm where \u{201c}{}\u{201d} stores files", check.name),
            "Someone else configured this special remote. git-annex sends no annexed files to it, \
             and git pushes to every remote wait, until you confirm its location.",
        )
        .child(prompt_details(
            theme,
            ui_scale_percent,
            "annex_remote_check_details",
            configuration,
        ))
        .child(prompt_buttons(ui_scale_percent, [confirm, not_mine, later]))
    }

    fn render_nested_repos(
        &self,
        notice: &NestedReposToast,
        theme: AppTheme,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let repo_id = notice.repo_id;
        let revision = notice.revision;
        let not_now = self.prompt_button(
            "nested_repos_not_now",
            if notice.count == 0 { "OK" } else { "Not now" },
            components::ButtonStyle::Outlined,
            PromptToastAction::NestedReposNotNow { repo_id, revision },
            theme,
            cx,
        );
        let choose = (notice.count > 0).then(|| {
            self.prompt_button(
                "nested_repos_choose",
                "Choose",
                components::ButtonStyle::Filled,
                PromptToastAction::ChooseNestedRepos { repo_id },
                theme,
                cx,
            )
        });
        let never = notice.offer_never.then(|| {
            self.prompt_button(
                "nested_repos_never",
                "Don\u{2019}t ask again for this repository",
                components::ButtonStyle::Outlined,
                PromptToastAction::NestedReposNeverAsk { repo_id, revision },
                theme,
                cx,
            )
        });
        let title = match notice.count {
            0 => format!("No repositories found inside {}", notice.parent_name),
            1 => format!("1 repository found inside {}", notice.parent_name),
            count => format!("{count} repositories found inside {}", notice.parent_name),
        };
        let subtitle = if notice.count == 0 {
            "Submodules, worktrees and repositories already open are not listed."
        } else {
            "Choose the ones to open as tabs. Nothing on disk changes."
        };
        prompt_form(theme, title, subtitle)
            .when(notice.truncated, |form| {
                form.child(prompt_details(
                    theme,
                    ui_scale_percent,
                    "nested_repos_truncated",
                    crate::view::nested_repos::NESTED_SCAN_TRUNCATED,
                ))
            })
            .child(prompt_buttons(
                ui_scale_percent,
                choose.into_iter().chain([not_now]).chain(never),
            ))
    }

    fn render_startup_crash_report(
        &self,
        report: &StartupCrashReportToast,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        // A native review action takes precedence over the issue tracker.
        let report_button = report.can_report.then(|| {
            self.prompt_button(
                "startup_crash_report_open",
                "Report Issue",
                components::ButtonStyle::Filled,
                PromptToastAction::ReportStartupCrash,
                theme,
                cx,
            )
        });
        let dismiss = self.prompt_button(
            "startup_crash_report_ignore",
            "Dismiss",
            components::ButtonStyle::Outlined,
            PromptToastAction::DismissStartupCrash,
            theme,
            cx,
        );
        prompt_form(
            theme,
            "Previous session report",
            format!(
                "Would you like to contribute by reporting the issue to the {} developers?",
                crate::view::product_name()
            ),
        )
        .child(
            div()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(report.summary.clone()),
        )
        .child(prompt_buttons(
            ui_scale_percent,
            report_button.into_iter().chain([dismiss]),
        ))
    }

    fn render_force_delete_branch(
        &self,
        offer: &ForceDeleteBranchToast,
        theme: AppTheme,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let generation = offer.prompt.generation;
        let delete = self.prompt_button(
            format!("force_delete_branch_go_{generation}"),
            PromptToast::FORCE_CONFIRM_LABEL,
            components::ButtonStyle::Danger,
            PromptToastAction::ForceDeleteBranch(offer.prompt.clone()),
            theme,
            cx,
        );
        let cancel = self.prompt_button(
            format!("force_delete_branch_cancel_{generation}"),
            "Cancel",
            components::ButtonStyle::Outlined,
            PromptToastAction::DismissForceDeleteBranch(offer.prompt.clone()),
            theme,
            cx,
        );
        prompt_form(theme, "Delete branch anyway?", offer.lead())
            .child(self.offer_command(
                format!("force_delete_branch_command_{generation}"),
                offer.command(),
                theme,
                cx,
            ))
            .child(prompt_buttons(ui_scale_percent, [delete, cancel]))
    }

    fn render_force_remove_worktree(
        &self,
        offer: &ForceRemoveWorktreeToast,
        theme: AppTheme,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let generation = offer.prompt.generation;
        let remove = self.prompt_button_disabled(
            format!("force_remove_worktree_go_{generation}"),
            PromptToast::FORCE_CONFIRM_LABEL,
            components::ButtonStyle::Danger,
            offer.status_is_stale.then_some(STALE_WORKTREE_STATUS),
            PromptToastAction::ForceRemoveWorktree(offer.prompt.clone()),
            theme,
            cx,
        );
        let cancel = self.prompt_button(
            format!("force_remove_worktree_cancel_{generation}"),
            "Cancel",
            components::ButtonStyle::Outlined,
            PromptToastAction::DismissForceRemoveWorktree(offer.prompt.clone()),
            theme,
            cx,
        );
        let path = components::TruncatedText::path(offer.shown_path(), theme.ui_text(12.0))
            .text_color(theme.colors.foreground.primary);
        prompt_form(theme, offer.title(), offer.lead())
            .child(self.offer_line(format!("force_remove_worktree_path_{generation}"), path, cx))
            .child(self.offer_command(
                format!("force_remove_worktree_command_{generation}"),
                offer.command(),
                theme,
                cx,
            ))
            .when(offer.status_is_stale, |this| {
                this.child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(STALE_WORKTREE_STATUS),
                )
            })
            .child(prompt_buttons(ui_scale_percent, [remove, cancel]))
    }
}

/// A prompt's title and the line under it, as tall as the badge beside them.
fn prompt_form(
    theme: AppTheme,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .child(
            div()
                .text_color(theme.colors.foreground.secondary)
                .child(subtitle.into()),
        )
}

/// Longer prompt text, scrolled within a few lines.
fn prompt_details(
    theme: AppTheme,
    ui_scale_percent: u32,
    id: &'static str,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    restrict_scroll_to_vertical_axis(
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .max_h(crate::ui_scale::scaler(ui_scale_percent)(96.0))
            .overflow_y_scroll(),
    )
    .child(
        div()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .child(text.into()),
    )
}

fn prompt_buttons(
    ui_scale_percent: u32,
    buttons: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>,
) -> gpui::Div {
    div()
        .pt_1()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(crate::ui_scale::scaler(ui_scale_percent)(8.0))
        .children(buttons)
}
