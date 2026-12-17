use super::{RepositorySettings, RepositorySettingsTarget};
use gitcomet_core::domain::{RemoteBranch, RepositoryMode, WORKING_TREE_REQUIRED_MESSAGE};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::inputs::SharedFlowFile;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::git_flow::{setup, shared};
use gitcomet_core::services::{CancellationToken, Result};

pub struct GitFlowSettings {
    pub snapshot: GitFlowSnapshot,
    pub local: Vec<String>,
    pub remote: Vec<RemoteBranch>,
    shared_file: SharedFlowFile,
}

impl GitFlowSettings {
    pub fn can_share(&self) -> bool {
        !matches!(self.shared_file, SharedFlowFile::Unreadable(_))
    }
}

pub enum GitFlowSettingsChange {
    Save(FlowConfig),
    UseShared { trust: bool },
    Export,
}

impl RepositorySettings {
    pub fn load_git_flow(&self, target: &RepositorySettingsTarget) -> Result<GitFlowSettings> {
        let repo = self.open_target(target)?;
        if repo.repository_mode()? == RepositoryMode::Bare {
            return Err(Error::new(ErrorKind::Backend(
                WORKING_TREE_REQUIRED_MESSAGE.into(),
            )));
        }
        let token = CancellationToken::new();
        let inputs = repo.git_flow_inputs(&token)?;
        let local = repo
            .list_branches(&token)?
            .into_iter()
            .map(|branch| branch.name)
            .collect();
        Ok(GitFlowSettings {
            snapshot: GitFlowSnapshot::from_inputs(&inputs),
            local,
            remote: repo.list_remote_branches(&token)?,
            shared_file: inputs.shared_file,
        })
    }

    pub fn save_git_flow(
        &self,
        target: &RepositorySettingsTarget,
        expected: &GitFlowSettings,
        change: GitFlowSettingsChange,
    ) -> Result<()> {
        let repo = self.open_target(target)?;
        let _lease = repo.acquire_git_flow_lease()?;
        let token = CancellationToken::new();
        let inputs = repo.git_flow_inputs(&token)?;
        let current = GitFlowSnapshot::from_inputs(&inputs);
        if current.config != expected.snapshot.config
            || (!matches!(change, GitFlowSettingsChange::Save(_))
                && (inputs.shared_file != expected.shared_file
                    || current.shared != expected.snapshot.shared))
        {
            return Err(Error::new(ErrorKind::Backend(
                "Git Flow settings changed since you opened them. Reload to review the changes."
                    .into(),
            )));
        }
        match change {
            GitFlowSettingsChange::Save(config) => {
                setup::save_settings(repo.as_ref(), &config, &token).map(|_| ())
            }
            GitFlowSettingsChange::UseShared { trust } => {
                // Apply exactly the paths the user reviewed. Another read here
                // could pick up a different file after the check above.
                let SharedFlowFile::Present(file) = &inputs.shared_file else {
                    return Err(Error::new(ErrorKind::Backend(
                        "There is no readable .gitflow file in this checkout.".into(),
                    )));
                };
                let edits = shared::shared_edits(&inputs.config, file, trust);
                if !edits.is_empty() {
                    repo.apply_git_flow_config(&edits)?;
                }
                Ok(())
            }
            GitFlowSettingsChange::Export if expected.can_share() => {
                repo.write_git_flow_shared_file(&shared::shared_file_entries(&inputs.config))
            }
            GitFlowSettingsChange::Export => Err(Error::new(ErrorKind::Backend(
                "Fix the unreadable .gitflow file and reload before exporting.".into(),
            ))),
        }
    }
}
