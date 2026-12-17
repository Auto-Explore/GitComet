//! The Setup and Settings dialogs: one form over the base branches and branch
//! types, saved as one command.

use super::super::ConfirmDialog;
use super::super::{DIALOG_900_WIDTH, PopoverHost, dialog_cancel_button, popover_scaled_px_fn};
use super::availability::{branch_names, flow_config};
use super::check::check;
use super::form::{FormMode, SettingsForm};
use super::setup::SetupPreset;
use super::{settings, setup, shared, table};
use crate::theme::AppTheme;
use crate::view::GitFlowPopoverKind;
use crate::view::components;
use gitcomet_core::git_flow::config::{DEFAULT_REMOTE, FlowConfig};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::{FALLBACK_PRODUCTION, default_production_branch};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::prelude::*;
use gpui::{Window, div, px};

/// The first of `production`, `main` and `master` this repository has.
fn production_branch(repo: &RepoState, remote: &str) -> &'static str {
    let (local, remote) = branch_names(repo, remote);
    default_production_branch(local, remote)
}

/// The dialog's title, and its submit button's label and id.
fn labels(mode: FormMode) -> (&'static str, &'static str, &'static str) {
    match mode {
        FormMode::Setup { .. } => ("Set up Git Flow", "Set Up", "git_flow_setup_submit"),
        FormMode::Settings => ("Git Flow settings", "Save", "git_flow_settings_submit"),
    }
}

/// The settings of the committed `.gitflow`, when it sets Git Flow up.
fn shared_config(repo: &RepoState) -> Option<&FlowConfig> {
    match &repo.git_flow {
        Loadable::Ready(snapshot) => snapshot.shared.as_ref()?.config.as_ref(),
        _ => None,
    }
}

/// `preset`'s rows: the file's for From .gitflow, else the preset over the
/// repository's own production branch.
fn preset_config(repo: &RepoState, preset: SetupPreset, remote: &str) -> FlowConfig {
    match (preset, shared_config(repo)) {
        (SetupPreset::Shared, Some(shared)) => shared.clone(),
        (SetupPreset::Shared, None) => FlowPreset::Custom.config(production_branch(repo, remote)),
        (SetupPreset::Fixed(preset), _) => FlowConfig {
            remote: remote.to_owned(),
            ..preset.config(production_branch(repo, remote))
        },
    }
}

/// What the dialog opens with: the saved settings for Settings, else the
/// `.gitflow` settings when there are some, else the classic preset.
fn initial_form(repo: &RepoState, kind: &GitFlowPopoverKind) -> (FormMode, FlowConfig) {
    let saved = flow_config(repo);
    if let (GitFlowPopoverKind::Settings, Some(saved)) = (kind, saved) {
        return (FormMode::Settings, saved.clone());
    }
    let remote = saved.map_or(DEFAULT_REMOTE, |saved| saved.remote.as_str());
    let preset = match shared_config(repo) {
        Some(_) => SetupPreset::Shared,
        None => SetupPreset::Fixed(FlowPreset::Classic),
    };
    (
        FormMode::Setup { preset },
        preset_config(repo, preset, remote),
    )
}

impl PopoverHost {
    fn git_flow_repo(&self, repo_id: RepoId) -> Option<&RepoState> {
        self.state.repos.iter().find(|repo| repo.id == repo_id)
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_dialog(
        &mut self,
        repo_id: RepoId,
        kind: GitFlowPopoverKind,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.git_flow.confirmation = None;
        self.git_flow.opened_revision = self
            .git_flow_repo(repo_id)
            .map_or(0, |repo| repo.git_flow_facts_rev);
        match kind {
            GitFlowPopoverKind::Setup | GitFlowPopoverKind::Settings => {}
            GitFlowPopoverKind::Start {
                type_id,
                start_point,
                name,
            } => {
                return self.prepare_git_flow_start(
                    repo_id,
                    type_id,
                    start_point,
                    name,
                    window,
                    cx,
                );
            }
            GitFlowPopoverKind::Finish { branch } => {
                return self.prepare_git_flow_finish(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::Update { branch } => {
                return self.prepare_git_flow_update(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::Integrate { branch } => {
                return self.prepare_git_flow_integrate(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::AbortConfirm | GitFlowPopoverKind::UndoConfirm => {
                window.focus(self.tab_scope.container(), cx);
                return;
            }
            GitFlowPopoverKind::NextActionMenu => return,
        }
        let Some((mode, config)) = self
            .git_flow_repo(repo_id)
            .map(|repo| initial_form(repo, &kind))
        else {
            self.git_flow.settings = None;
            return;
        };
        let form = SettingsForm::new(repo_id, mode, config, window, cx);
        if let Some(first) = form.bases.first() {
            let focus = first.name.read(cx).focus_handle();
            window.focus(&focus, cx);
        }
        self.git_flow.settings = Some(form);
    }

    pub(in crate::view::panels::popover) fn select_git_flow_preset(
        &mut self,
        preset: SetupPreset,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(form) = self.git_flow.settings.as_ref() else {
            return;
        };
        let config = match self.git_flow_repo(form.repo_id) {
            Some(repo) => preset_config(repo, preset, form.remote()),
            None => FlowPreset::Custom.config(FALLBACK_PRODUCTION),
        };
        if let Some(form) = self.git_flow.settings.as_mut() {
            form.mode = FormMode::Setup { preset };
            form.set_rows(&config, window, cx);
        }
        cx.notify();
    }

    /// Saves the form when nothing stops it.
    pub(in crate::view::panels::popover) fn submit_git_flow_settings(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(form) = self.git_flow.settings.as_ref() else {
            return;
        };
        let repo_id = form.repo_id;
        let config = form.config(cx);
        let Some(repo) = self.git_flow_repo(repo_id) else {
            return;
        };
        if !check(&config, repo).errors.is_empty() {
            return;
        }
        self.store
            .dispatch(Msg::GitFlow(GitFlowMsg::SaveSettings { repo_id, config }));
        self.close_popover_and_restore_focus(window, cx);
    }

    /// Rewrites the saved settings, so git-flow AVH's keys follow them again.
    /// The dialog stays open with its edits; the problem clears on reload.
    pub(in crate::view::panels::popover) fn make_git_flow_keys_match(&mut self) {
        let Some(repo_id) = self.git_flow.settings.as_ref().map(|form| form.repo_id) else {
            return;
        };
        let Some(config) = self.git_flow_repo(repo_id).and_then(flow_config).cloned() else {
            return;
        };
        self.store
            .dispatch(Msg::GitFlow(GitFlowMsg::SaveSettings { repo_id, config }));
    }
}

/// The notes under the form show this many lines, so their height is fixed.
const NOTE_LINES: usize = 2;
const NOTE_TEXT_SIZE: f32 = 12.0;
/// GPUI's default line height for the note text, as in `checkbox_row`.
const NOTE_LINE_HEIGHT: f32 = NOTE_TEXT_SIZE * 1.618;

/// At most `NOTE_LINES` lines of one colour, the last counting the rest.
fn note_lines(
    lines: &[String],
    color: gpui::Rgba,
    theme: AppTheme,
    selector: &'static str,
) -> gpui::Div {
    div()
        .debug_selector(move || selector.to_string())
        .flex()
        .flex_col()
        .children(shown_notes(lines).into_iter().map(|line| {
            div()
                .text_size(theme.ui_text(NOTE_TEXT_SIZE))
                .text_color(color)
                .child(line)
        }))
}

fn shown_notes(lines: &[String]) -> Vec<String> {
    if lines.len() <= NOTE_LINES {
        return lines.to_vec();
    }
    let mut shown = lines[..NOTE_LINES - 1].to_vec();
    shown.push(format!("…and {} more.", lines.len() - (NOTE_LINES - 1)));
    shown
}

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scaled_px = popover_scaled_px_fn(cx);
    let Some(form) = this.git_flow.settings.as_ref() else {
        return div();
    };
    let (title, submit_label, submit_id) = labels(form.mode);
    let config = form.config(cx);
    let repo = this.git_flow_repo(repo_id);
    let report = repo.map(|repo| check(&config, repo)).unwrap_or_default();
    let mut problems = match repo.map(|repo| &repo.git_flow) {
        Some(Loadable::Ready(snapshot)) => snapshot.problems.clone(),
        _ => Vec::new(),
    };
    if let (Some(saved), Some(repo)) = (repo.and_then(flow_config), repo)
        && let Some(branches) = repo.branches.ready()
    {
        problems.extend(saved.missing_bases(branches.iter().map(|branch| branch.name.as_str())));
    }

    let shared = match repo.map(|repo| &repo.git_flow) {
        Some(Loadable::Ready(snapshot)) => Some(snapshot.shared.as_ref()),
        _ => None,
    };
    let mut dialog = ConfirmDialog::new(title, DIALOG_900_WIDTH);
    match form.mode {
        FormMode::Setup { preset } => {
            let has_shared = repo.and_then(shared_config).is_some();
            dialog = dialog.section(setup::preset_picker(preset, has_shared, theme, cx));
        }
        FormMode::Settings => {
            if !problems.is_empty() {
                dialog = dialog.section(settings::problems(&problems, theme, cx));
            }
            if let Some(shared) = shared {
                dialog = dialog.section(shared::section(form, shared, theme, cx));
            }
            dialog = dialog.divider(theme);
        }
    }
    // A fixed height either way, so the footer stays put while typing.
    let notes = if report.errors.is_empty() {
        note_lines(
            &report.creations,
            theme.colors.foreground.secondary,
            theme,
            "git_flow_creations",
        )
    } else {
        note_lines(
            &report.errors,
            theme.colors.status.danger.foreground,
            theme,
            "git_flow_errors",
        )
    };
    dialog = dialog
        .section(table::bases(form, theme, cx))
        .section(table::topics(form, theme, cx))
        .divider(theme)
        .section(
            div()
                .px_2()
                .py_1()
                .h(scaled_px(NOTE_LINE_HEIGHT * NOTE_LINES as f32) + px(8.0))
                .child(notes),
        );
    dialog.render(
        theme,
        dialog_cancel_button("git_flow_cancel", "git_flow_cancel_hint", theme, cx),
        components::Button::new(submit_id, submit_label)
            .style(components::ButtonStyle::Filled)
            .disabled(!report.errors.is_empty())
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_settings(window, cx);
            }),
        cx,
    )
}
