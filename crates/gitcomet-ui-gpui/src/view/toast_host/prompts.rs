//! Notifications that ask the user something and wait for the answer: they
//! never expire, have no close button and are never pushed out of view.

use super::*;
use crate::kit::focus_order::TabScopeExt as _;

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
}

/// A question the user has to answer before something can go on.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) enum PromptToast {
    Auth(AuthPromptToast),
    AnnexRemoteCheck(AnnexRemoteCheckToast),
    StartupCrashReport(StartupCrashReportToast),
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

/// The previous session ended in a crash; offer to report it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct StartupCrashReportToast {
    pub(in crate::view) summary: String,
    pub(in crate::view) can_report: bool,
}

impl PromptToast {
    /// Stable while the same question is up, so its entrance plays once.
    fn animation_key(&self) -> (&'static str, u64) {
        match self {
            Self::Auth(prompt) => ("prompt_toast_auth", prompt.generation),
            Self::AnnexRemoteCheck(check) => ("prompt_toast_annex", check.repo_id.0),
            Self::StartupCrashReport(_) => ("prompt_toast_crash", 0),
        }
    }

    fn kind(&self) -> components::ToastKind {
        match self {
            Self::Auth(prompt) if prompt.error.is_some() => components::ToastKind::Error,
            Self::Auth(_) | Self::AnnexRemoteCheck(_) | Self::StartupCrashReport(_) => {
                components::ToastKind::Warning
            }
        }
    }
}

impl ToastHost {
    pub(in crate::view) fn sync_prompts(
        &mut self,
        next: Vec<PromptToast>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.prompts != next {
            self.prompts = next;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn prompts_for_tests(&self) -> &[PromptToast] {
        &self.prompts
    }

    fn prompt_button(
        &self,
        id: &'static str,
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
        id: &'static str,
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

    pub(super) fn render_prompt_toast(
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
        };
        let id = match prompt {
            PromptToast::Auth(_) => "auth_prompt_toast",
            PromptToast::AnnexRemoteCheck(_) => "annex_remote_check",
            PromptToast::StartupCrashReport(_) => "startup_crash_report",
        };
        // No close button, so the card needs no room kept for one.
        let card = components::toast(theme, ui_scale_percent, prompt.kind(), body)
            .pr(ui_scale.px(14.0))
            .max_w(max_width);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .relative()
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
