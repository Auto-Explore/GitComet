//! Repository Settings, General: the Linux Git a repository inside a WSL
//! distribution uses. Git for such a repository runs inside the distribution;
//! this picks which binary there, for this repository only.

use super::RepositoryWindow;
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_core::agent;
use gitcomet_core::wsl::{self, WslLocation};
use gpui::prelude::*;
use gpui::{App, Entity, div, px};
use std::path::Path;

const UNCHANGED: &str = "The Linux Git has not changed.";

pub(super) struct WslGitField {
    location: WslLocation,
    pub(super) input: Entity<components::TextInput>,
    saved: String,
    error: Option<String>,
    agent_error: Option<String>,
}

impl WslGitField {
    /// The field for a repository on the WSL share; `None` for any other.
    pub(super) fn new(workdir: &Path, cx: &mut gpui::Context<RepositoryWindow>) -> Option<Self> {
        let location = wsl::wsl_location(workdir)?;
        // This repository's own choice; one made for a folder above it
        // applies while the field is empty, which the placeholder says.
        let saved = wsl::chosen_git_program(&location).unwrap_or_default();
        let effective = wsl::git_program(&location);
        let placeholder = if effective == "git" {
            "git, from the distribution's PATH".to_owned()
        } else {
            format!("{effective}, chosen for a folder above this one")
        };
        let input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: placeholder.into(),
                    ..Default::default()
                },
                cx,
            );
            input.set_text(saved.clone(), cx);
            input
        });
        cx.observe(&input, |this, input, cx| {
            if input.update(cx, |input, _| input.take_enter_pressed()) {
                this.save_wsl_git(cx);
            }
            cx.notify();
        })
        .detach();
        Some(Self {
            location,
            input,
            saved,
            error: None,
            agent_error: None,
        })
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_owned()
    }
}

impl RepositoryWindow {
    fn toggle_wsl_agent(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(field) = self.wsl_git.as_mut() else {
            return;
        };
        let distro = &field.location.distro;
        let enabled = !agent::enabled(distro);
        match crate::session_writes::persist_wsl_agent(distro, enabled) {
            Ok(()) => {
                agent::set_enabled(distro, enabled);
                field.agent_error = None;
            }
            Err(error) => field.agent_error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn agent_section(
        &self,
        field: &WslGitField,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let distro = &field.location.distro;
        let enabled = agent::enabled(distro);
        let toggle = components::Button::new(
            "repository_wsl_agent",
            if enabled {
                "Disable agent"
            } else {
                "Enable agent"
            },
        )
        .on_click(theme, cx, |view, _, _, cx| view.toggle_wsl_agent(cx));
        let status = if wsl::git_program(&field.location) != "git" {
            "This repository uses a custom Git path, so the agent is unavailable."
        } else if enabled {
            agent::last_launch(distro).unwrap_or("Enabled for the next launch.")
        } else {
            "Disabled for the next launch."
        };
        let description = format!(
            "Run blame, line counts and file watching inside {distro} for all its repositories. \
             Uses the existing Python 3 interpreter and installs nothing. \
             Restart the app after changing this setting. {status}"
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("Experimental agent in {distro}"))
                    .child(toggle),
            )
            .child(
                div()
                    .text_size(theme.ui_text(13.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(description),
            )
            .when_some(field.agent_error.clone(), |section, error| {
                section.child(format!("Could not save agent settings. {error}"))
            })
    }

    pub(super) fn wsl_git_dirty(&self, cx: &App) -> bool {
        self.wsl_git
            .as_ref()
            .is_some_and(|field| field.text(cx) != field.saved)
    }

    /// Applies the Linux Git to commands started from now on and saves it.
    pub(super) fn save_wsl_git(&mut self, cx: &mut gpui::Context<Self>) {
        let workdir = self.target.workdir.clone();
        let Some(field) = self.wsl_git.as_mut() else {
            return;
        };
        let program = field.input.read(cx).text().trim().to_owned();
        if program == field.saved {
            return;
        }
        let chosen = (!program.is_empty()).then_some(program.as_str());
        wsl::set_git_program(&workdir, chosen);
        match crate::session_writes::persist_wsl_git_program(&workdir, chosen) {
            Ok(()) => {
                field.saved = program;
                field.error = None;
            }
            Err(error) => field.error = Some(error.to_string()),
        }
        cx.notify();
    }

    /// The Linux Git section of the General card, for a repository in WSL.
    pub(super) fn wsl_git_section(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let field = self.wsl_git.as_ref()?;
        let secondary = || {
            div()
                .px_2()
                .text_size(theme.ui_text(13.0))
                .text_color(theme.colors.foreground.secondary)
        };
        let save = components::Button::new("repository_wsl_git_save", "Save")
            .style(components::ButtonStyle::Filled)
            .disabled_reason((!self.wsl_git_dirty(cx)).then_some(UNCHANGED))
            .on_click(theme, cx, |view, _, _, cx| view.save_wsl_git(cx));
        let distro = &field.location.distro;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .pt_2()
                        .text_size(theme.ui_text(14.0))
                        .child(format!("Linux Git in {}", wsl::display_label(&field.location))),
                )
                .child(
                    div()
                        .px_2()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .debug_selector(|| "repository_wsl_git_input".into())
                                .flex_1()
                                .min_w(px(0.0))
                                .child(field.input.clone()),
                        )
                        .child(save),
                )
                .child(secondary().child(format!(
                    "Git for this repository runs inside {distro}, with its credentials and SSH keys. \
                     Leave this empty to use git from its PATH, or enter a path such as /usr/local/bin/git. \
                     Commands started after saving use it."
                )))
                .when(
                    agent::bundled() && std::env::var_os("GITCOMET_WSL_AGENT").is_none(),
                    |section| section.child(self.agent_section(field, theme, cx)),
                )
                .when_some(field.error.clone(), |section, error| {
                    section.child(
                        secondary()
                            .text_color(theme.colors.status.danger.foreground)
                            .child(format!("Could not save the Linux Git. {error}")),
                    )
                }),
        )
    }
}
