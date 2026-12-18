//! Setting a repository up for Git Flow: the production branch to suggest,
//! the base branches to create, and the save that does both.

use crate::domain::{CommitId, Upstream};
use crate::error::{Error, ErrorKind};
use crate::git_flow::config::FlowConfig;
use crate::services::{CancellationToken, CommandOutput, GitRepository, Result};
use rustc_hash::{FxHashMap, FxHashSet};

/// Checked in order; the first that exists names the production branch.
const PRODUCTION_CANDIDATES: [&str; 3] = ["production", "main", "master"];
pub const FALLBACK_PRODUCTION: &str = "main";
const SAVE_COMMAND: &str = "git flow init";

/// The first of `production`, `main` and `master` that exists locally or on
/// the remote, else `main`.
pub fn default_production_branch<'a>(
    local: impl IntoIterator<Item = &'a str>,
    remote: impl IntoIterator<Item = &'a str>,
) -> &'static str {
    let existing: FxHashSet<&str> = local.into_iter().chain(remote).collect();
    PRODUCTION_CANDIDATES
        .into_iter()
        .find(|candidate| existing.contains(candidate))
        .unwrap_or(FALLBACK_PRODUCTION)
}

/// Where a missing base branch is created from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BaseSource {
    /// Its copy on the Git Flow remote, which it then tracks.
    Remote,
    /// Its parent base branch, which exists by then.
    Parent(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BaseCreation {
    pub name: String,
    pub source: BaseSource,
}

/// A base branch without a parent that exists nowhere, so nothing can start it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MissingTrunk {
    pub name: String,
}

/// The base branches to create, parents first: from the remote copy when there
/// is one, else from the parent. `remote` holds the Git Flow remote's branch
/// names without the remote prefix. Expects settings that pass `validate`.
pub fn missing_base_branches<'a>(
    config: &FlowConfig,
    local: impl IntoIterator<Item = &'a str>,
    remote: impl IntoIterator<Item = &'a str>,
) -> std::result::Result<Vec<BaseCreation>, MissingTrunk> {
    let mut available: FxHashSet<&str> = local.into_iter().collect();
    let remote: FxHashSet<&str> = remote.into_iter().collect();
    let mut creations = Vec::new();
    for missing in &config.bases {
        // Up the parent chain to the first branch that exists, child first.
        let mut chain = Vec::new();
        let mut current = missing;
        while !available.contains(current.name.as_str()) {
            if remote.contains(current.name.as_str()) {
                chain.push((current, BaseSource::Remote));
                break;
            }
            let parent = current
                .parent
                .as_deref()
                .and_then(|parent| config.bases.iter().find(|base| base.name == parent))
                .ok_or_else(|| MissingTrunk {
                    name: current.name.clone(),
                })?;
            chain.push((current, BaseSource::Parent(parent.name.clone())));
            current = parent;
        }
        for (base, source) in chain.into_iter().rev() {
            available.insert(base.name.as_str());
            creations.push(BaseCreation {
                name: base.name.clone(),
                source,
            });
        }
    }
    Ok(creations)
}

/// Creates the missing base branches, then writes the settings.
pub fn save_settings(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    if let Some(error) = config.validate().into_iter().next() {
        return Err(Error::new(ErrorKind::Backend(error.to_string())));
    }
    let local = repo.list_branches(cancellation)?;
    let remote: Vec<_> = repo
        .list_remote_branches(cancellation)?
        .into_iter()
        .filter(|branch| branch.remote == config.remote)
        .collect();
    let creations = missing_base_branches(
        config,
        local.iter().map(|branch| branch.name.as_str()),
        remote.iter().map(|branch| branch.name.as_str()),
    )
    .map_err(|missing| {
        Error::new(ErrorKind::Backend(format!(
            "{} exists neither locally nor on {}. Create it, then set up Git Flow.",
            missing.name, config.remote
        )))
    })?;
    let mut targets: FxHashMap<&str, CommitId> = local
        .iter()
        .map(|branch| (branch.name.as_str(), branch.target.clone()))
        .collect();
    let mut created = Vec::new();
    for creation in &creations {
        cancellation.check_cancelled()?;
        let target = match &creation.source {
            BaseSource::Remote => remote
                .iter()
                .find(|branch| branch.name == creation.name)
                .map(|branch| branch.target.clone()),
            BaseSource::Parent(parent) => targets.get(parent.as_str()).cloned(),
        }
        .ok_or_else(|| {
            Error::new(ErrorKind::Backend(format!(
                "Could not find where to create {}.",
                creation.name
            )))
        })?;
        repo.create_branch(&creation.name, &target)?;
        if creation.source == BaseSource::Remote {
            repo.set_upstream_branch_with_output(
                &creation.name,
                &Upstream {
                    remote: config.remote.clone(),
                    branch: creation.name.clone(),
                },
            )?;
        }
        targets.insert(creation.name.as_str(), target);
        created.push(CommandOutput {
            stdout: format!("Created {}", creation.name),
            ..CommandOutput::empty_success(SAVE_COMMAND)
        });
    }
    let current = repo.git_flow_inputs(cancellation)?.config;
    repo.apply_git_flow_config(&config.to_edits(&current))?;
    Ok(CommandOutput::combine(SAVE_COMMAND, &created))
}

#[cfg(test)]
mod tests;
