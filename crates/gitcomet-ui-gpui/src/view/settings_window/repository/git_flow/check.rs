//! What stops a save, and the base branches a save creates.

use super::branch_names;
use gitcomet_core::git_flow::config::{FlowConfig, FlowSource};
use gitcomet_core::git_flow::setup::{BaseSource, missing_base_branches};
use gitcomet_state::store::repository_settings::GitFlowSettings;

#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct Check {
    /// Any error disables saving.
    pub(super) can_save: bool,
    pub(super) errors: Vec<String>,
    pub(super) creations: Vec<String>,
}

pub(super) fn check(config: &FlowConfig, repo: &GitFlowSettings) -> Check {
    let errors: Vec<String> = config.validate().iter().map(ToString::to_string).collect();
    if !errors.is_empty() {
        return Check {
            errors,
            ..Default::default()
        };
    }
    let (local, remote) = branch_names(repo, &config.remote);
    match missing_base_branches(config, local, remote) {
        Ok(creations) => Check {
            can_save: repo.snapshot.config.as_ref() != Some(config)
                || config.source == FlowSource::Avh
                || !repo.snapshot.problems.is_empty()
                || !creations.is_empty(),
            errors: Vec::new(),
            creations: creations
                .into_iter()
                .map(|creation| match creation.source {
                    BaseSource::Remote => format!(
                        "Creates {} from {}/{}.",
                        creation.name, config.remote, creation.name
                    ),
                    BaseSource::Parent(parent) => {
                        format!("Creates {} from {parent}.", creation.name)
                    }
                })
                .collect(),
        },
        Err(missing) => Check {
            errors: vec![format!(
                "{} doesn't exist here or on {}. Create it first.",
                missing.name, config.remote
            )],
            ..Default::default()
        },
    }
}
