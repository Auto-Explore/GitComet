use super::{RepositorySettingsTarget, RepositoryWindow};
use crate::view::GitCometView;
use gitcomet_core::git_flow::config::{DEFAULT_REMOTE, FlowConfig};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::default_production_branch;
use gitcomet_state::msg::{Msg, RepoExternalChange};
use gitcomet_state::store::repository_settings::{GitFlowSettings, GitFlowSettingsChange};
use gpui::{App, Window};

mod card;
mod check;
mod form;
mod settings;
mod setup;
mod shared;
mod summary;
mod table;

use form::SettingsForm;
use setup::SetupPreset;

#[derive(Default)]
pub(super) enum GitFlowPage {
    #[default]
    Unloaded,
    Loading,
    Failed(String),
    NoCommits,
    Ready(Box<SettingsForm>),
}

enum SaveStatus {
    Idle,
    Saving,
    Failed(String),
    Saved(&'static str),
}

impl GitFlowPage {
    pub(super) fn form(&self) -> Option<&SettingsForm> {
        match self {
            Self::Ready(form) => Some(form),
            _ => None,
        }
    }

    fn form_mut(&mut self) -> Option<&mut SettingsForm> {
        match self {
            Self::Ready(form) => Some(form),
            _ => None,
        }
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.form().is_some_and(|form| form.dirty(cx))
    }

    pub(super) fn saving(&self) -> bool {
        self.form()
            .is_some_and(|form| matches!(form.status, SaveStatus::Saving))
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self, Self::Loading) || self.saving()
    }
}

fn branch_names<'a>(
    data: &'a GitFlowSettings,
    remote: &'a str,
) -> (
    impl Iterator<Item = &'a str> + 'a,
    impl Iterator<Item = &'a str> + 'a,
) {
    let local = data.local.iter().map(String::as_str);
    let remote = data
        .remote
        .iter()
        .filter(move |branch| branch.remote == remote)
        .map(|branch| branch.name.as_str());
    (local, remote)
}

fn shared_config(data: &GitFlowSettings) -> Option<&FlowConfig> {
    data.snapshot.shared.as_ref()?.config.as_ref()
}

fn preset_config(data: &GitFlowSettings, preset: SetupPreset) -> FlowConfig {
    let remote = data
        .snapshot
        .config
        .as_ref()
        .map_or(DEFAULT_REMOTE, |saved| saved.remote.as_str());
    let (local, upstream) = branch_names(data, remote);
    let branch = default_production_branch(local, upstream);
    match preset {
        SetupPreset::Shared => shared_config(data)
            .cloned()
            .unwrap_or_else(|| FlowPreset::Custom.config(branch)),
        SetupPreset::Fixed(preset) => FlowConfig {
            remote: remote.to_owned(),
            ..preset.config(branch)
        },
    }
}

fn refresh_tabs(target: &RepositorySettingsTarget, export: bool, cx: &mut App) {
    for handle in cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<GitCometView>())
    {
        let _ = handle.read_with(cx, |view, _| {
            for repo in &view.state.repos {
                if repo.spec.workdir == target.workdir
                    || (!export
                        && repo
                            .shared_preferences
                            .as_ref()
                            .is_some_and(|prefs| prefs.key == target.key))
                {
                    view.store.dispatch(Msg::RepoExternallyChanged {
                        repo_id: repo.id,
                        change: if export {
                            RepoExternalChange::worktree()
                        } else {
                            RepoExternalChange::git_state()
                        },
                    });
                }
            }
        });
    }
}

impl RepositoryWindow {
    pub(super) fn load_git_flow(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.read_git_flow(None, window, cx);
    }

    fn read_git_flow(
        &mut self,
        saved: Option<&'static str>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.git_flow = GitFlowPage::Loading;
        let settings = self.settings.clone();
        let target = self.target.clone();
        let workdir = target.workdir.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result =
                crate::ui_runtime::background_compute(move || settings.load_git_flow(&target))
                    .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.target.workdir != workdir {
                    return;
                }
                view.git_flow = match result {
                    Err(error) => GitFlowPage::Failed(error.to_string()),
                    Ok(data) if data.local.is_empty() && data.snapshot.config.is_none() => {
                        GitFlowPage::NoCommits
                    }
                    Ok(data) => {
                        let (preset, config) = if let Some(config) = &data.snapshot.config {
                            (None, config.clone())
                        } else {
                            let preset = if shared_config(&data).is_some() {
                                SetupPreset::Shared
                            } else {
                                SetupPreset::Fixed(FlowPreset::Classic)
                            };
                            (Some(preset), preset_config(&data, preset))
                        };
                        let mut form = SettingsForm::new(data, preset, config, window, cx);
                        if let Some(message) = saved {
                            form.status = SaveStatus::Saved(message);
                        }
                        GitFlowPage::Ready(Box::new(form))
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select_git_flow_preset(
        &mut self,
        preset: SetupPreset,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(form) = self.git_flow.form_mut() else {
            return;
        };
        let config = preset_config(&form.data, preset);
        form.preset = Some(preset);
        form.set_rows(&config, window, cx);
        cx.notify();
    }

    fn submit_git_flow_settings(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(form) = self.git_flow.form() else {
            return;
        };
        let config = form.config(cx);
        if !check::check(&config, &form.data).can_save {
            return;
        }
        self.save_git_flow(GitFlowSettingsChange::Save(config), window, cx);
    }

    fn save_git_flow(
        &mut self,
        change: GitFlowSettingsChange,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(form) = self.git_flow.form_mut() else {
            return;
        };
        if matches!(form.status, SaveStatus::Saving)
            || (!matches!(change, GitFlowSettingsChange::Save(_)) && form.dirty(cx))
        {
            return;
        }
        let message = match &change {
            GitFlowSettingsChange::Save(_) => "Git Flow settings saved.",
            GitFlowSettingsChange::UseShared { .. } => "Applied the team's settings.",
            GitFlowSettingsChange::Export => {
                "Saved .gitflow in this worktree. Commit the file to share it."
            }
        };
        let export = matches!(change, GitFlowSettingsChange::Export);
        form.status = SaveStatus::Saving;
        let data = form.data.clone();
        let settings = self.settings.clone();
        let target = self.target.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result = crate::ui_runtime::background_compute(move || {
                settings.save_git_flow(&target, &data, change)
            })
            .await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(()) => {
                    refresh_tabs(&view.target, export, cx);
                    view.read_git_flow(Some(message), window, cx);
                }
                Err(error) => {
                    if let Some(form) = view.git_flow.form_mut() {
                        form.status = SaveStatus::Failed(error.to_string());
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
