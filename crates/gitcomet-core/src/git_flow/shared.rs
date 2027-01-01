//! The committed `.gitflow` (§5.9): which of its keys a team shares, how
//! they differ from the clone's own, copying them into the clone with or
//! without trust in its paths, and saving the clone's to the file.

use crate::git_flow::config::parse_bool;
use crate::git_flow::inputs::{ConfigEntry, ConfigScope, GitFlowInputs, SharedFlowFile};
use crate::git_flow::run::{FlowRefusal, refused};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{CancellationToken, CommandOutput, GitRepository, Result};

/// Set when the user trusts the paths in `.gitflow`.
pub const TRUST_KEY: &str = "gitflow.shared.trusthooks";
/// Set in the user's config to copy `.gitflow` into a clone without Git
/// Flow settings when it opens.
pub const AUTO_INIT_KEY: &str = "gitflow.shared.autoinit";
const COMMAND: &str = "git flow";

const STRUCTURAL_KEYS: [&str; 5] = [
    "gitflow.version",
    "gitflow.initialized",
    "gitflow.origin",
    "gitflow.branch.master",
    "gitflow.branch.develop",
];
const PREFIX_SUBSECTION: &str = "prefix";
const BRANCH_SUBSECTION: &str = "branch";
const BRANCH_PROPERTIES: [&str; 10] = [
    "type",
    "parent",
    "startpoint",
    "prefix",
    "upstreamstrategy",
    "downstreamstrategy",
    "tag",
    "tagprefix",
    "autoupdate",
    "worktree",
];
/// Per-command options shared whatever their value.
const TEXT_OPTIONS: [&str; 3] = ["merge", "mergemessage", "updatemessage"];
const PATH_KEYS: [&str; 2] = ["gitflow.path.hooks", "gitflow.worktreepath"];
const PATH_OPTIONS: [&str; 2] = ["messagefile", "signingkey"];
/// Subsections that never hold per-command options.
const NOT_COMMANDS: [&str; 5] = ["branch", "worktree", "prefix", "path", "shared"];

/// How a key in `.gitflow` is shared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sharing {
    /// Copied whenever the team's settings are used.
    Plain,
    /// A path, which runs scripts or reads and writes files: copied only
    /// with trust.
    Path,
}

/// Whether and how `entry` is shared; `None` for every key off the
/// allowlist, such as branch state and the control keys.
pub fn sharing(entry: &ConfigEntry) -> Option<Sharing> {
    let key = entry.key.as_str();
    if PATH_KEYS.contains(&key) {
        return Some(Sharing::Path);
    }
    if STRUCTURAL_KEYS.contains(&key) {
        return Some(Sharing::Plain);
    }
    let parsed = FlowKey::parse(key)?;
    let subsection = parsed.subsection.as_deref()?;
    let name = parsed.name.as_str();
    if subsection == PREFIX_SUBSECTION {
        return Some(Sharing::Plain);
    }
    let (first, rest) = subsection.split_once('.')?;
    if first == BRANCH_SUBSECTION {
        return BRANCH_PROPERTIES.contains(&name).then_some(Sharing::Plain);
    }
    if NOT_COMMANDS.contains(&first) || rest.contains('.') {
        return None;
    }
    if PATH_OPTIONS.contains(&name) {
        Some(Sharing::Path)
    } else if TEXT_OPTIONS.contains(&name) || parse_bool(entry.value.as_deref()).is_some() {
        Some(Sharing::Plain)
    } else {
        None
    }
}

/// One shared key, with its last value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedValue {
    pub key: String,
    /// `None` for a key written without `=`, which Git reads as true.
    pub value: Option<String>,
    pub sharing: Sharing,
}

impl SharedValue {
    /// The value as Git reads it.
    pub fn text(&self) -> &str {
        self.value.as_deref().unwrap_or("true")
    }
}

/// The shared keys among `entries`, each once with its last value, in the
/// order they first appear.
pub fn shared_values<'a>(entries: impl IntoIterator<Item = &'a ConfigEntry>) -> Vec<SharedValue> {
    let mut values: Vec<SharedValue> = Vec::new();
    for entry in entries {
        let Some(sharing) = sharing(entry) else {
            continue;
        };
        match values.iter_mut().find(|known| known.key == entry.key) {
            Some(known) => known.value.clone_from(&entry.value),
            None => values.push(SharedValue {
                key: entry.key.clone(),
                value: entry.value.clone(),
                sharing,
            }),
        }
    }
    values
}

/// The clone's own shared keys: its repository config, what "Use the
/// team's settings" writes.
fn local_values(config: &[ConfigEntry]) -> Vec<SharedValue> {
    shared_values(
        config
            .iter()
            .filter(|entry| entry.scope == ConfigScope::Local),
    )
}

/// A key whose value differs between the clone and `.gitflow`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedDifference {
    pub key: String,
    /// `None` when the clone lacks the key.
    pub local: Option<String>,
    /// `None` when the file lacks it.
    pub file: Option<String>,
    pub sharing: Sharing,
}

/// The shared keys that differ between the clone's config and the file: the
/// file's keys in its order, then the keys only the clone has.
pub fn shared_diff(local: &[ConfigEntry], file: &[ConfigEntry]) -> Vec<SharedDifference> {
    let local = local_values(local);
    let file = shared_values(file);
    let mut differences = Vec::new();
    for shared in &file {
        let own = local.iter().find(|own| own.key == shared.key);
        if own.map(SharedValue::text) != Some(shared.text()) {
            differences.push(SharedDifference {
                key: shared.key.clone(),
                local: own.map(|own| own.text().to_owned()),
                file: Some(shared.text().to_owned()),
                sharing: shared.sharing,
            });
        }
    }
    for own in local
        .iter()
        .filter(|own| file.iter().all(|shared| shared.key != own.key))
    {
        differences.push(SharedDifference {
            key: own.key.clone(),
            local: Some(own.text().to_owned()),
            file: None,
            sharing: own.sharing,
        });
    }
    differences
}

/// The edits that make the clone's shared keys the file's: every differing
/// key set, paths only with `trust`, and every shared key the file no
/// longer has removed. Trusting records `gitflow.shared.trustHooks`.
pub fn shared_edits(local: &[ConfigEntry], file: &[ConfigEntry], trust: bool) -> Vec<ConfigEdit> {
    let mut edits = Vec::new();
    for difference in shared_diff(local, file) {
        let Some(key) = FlowKey::parse(&difference.key) else {
            continue;
        };
        match difference.file {
            Some(_) if difference.sharing == Sharing::Path && !trust => {}
            Some(value) => edits.push(ConfigEdit::Set { key, value }),
            None => edits.push(ConfigEdit::Unset { key }),
        }
    }
    if trust && let Some(key) = FlowKey::parse(TRUST_KEY) {
        edits.push(ConfigEdit::Set {
            key,
            value: "true".to_owned(),
        });
    }
    edits
}

/// The clone's shared keys as "Save to `.gitflow`" writes them.
pub fn shared_file_entries(config: &[ConfigEntry]) -> Vec<ConfigEntry> {
    local_values(config)
        .into_iter()
        .map(|shared| ConfigEntry::new(shared.key, shared.value.as_deref()))
        .collect()
}

fn effective_flag(config: &[ConfigEntry], key: &str) -> bool {
    config
        .iter()
        .rev()
        .find(|entry| entry.key == key)
        .and_then(|entry| parse_bool(entry.value.as_deref()))
        == Some(true)
}

/// Whether to copy `.gitflow` as the repository opens: the user's config
/// sets `gitflow.shared.autoInit`, the file shares keys, and the clone has
/// none of its own. `Some(trust)` when it should, trusting the file's paths
/// only under `gitflow.shared.trustHooks`.
pub fn auto_init(inputs: &GitFlowInputs) -> Option<bool> {
    let SharedFlowFile::Present(file) = &inputs.shared_file else {
        return None;
    };
    let wanted = effective_flag(&inputs.config, AUTO_INIT_KEY)
        && !shared_values(file).is_empty()
        && local_values(&inputs.config).is_empty();
    wanted.then(|| effective_flag(&inputs.config, TRUST_KEY))
}

/// "Use the team's settings": copies the file's shared keys into the
/// clone's config, paths only with `trust`, and removes the shared keys the
/// file no longer has.
pub fn use_shared_settings(
    repo: &dyn GitRepository,
    trust: bool,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let inputs = repo.git_flow_inputs(cancellation)?;
    let SharedFlowFile::Present(file) = &inputs.shared_file else {
        return Err(refused(FlowRefusal::NoSharedFile));
    };
    let edits = shared_edits(&inputs.config, file, trust);
    if !edits.is_empty() {
        repo.apply_git_flow_config(&edits)?;
    }
    let lines: Vec<String> = edits
        .iter()
        .map(|edit| match edit {
            ConfigEdit::Set { key, value } => format!("Set {key} to {value}"),
            ConfigEdit::Unset { key } => format!("Remove {key}"),
        })
        .collect();
    Ok(CommandOutput {
        stdout: lines.join("\n"),
        ..CommandOutput::empty_success(COMMAND)
    })
}

/// "Save to `.gitflow`": writes the clone's shared keys to the file, for the
/// user to commit.
pub fn save_shared_file(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let inputs = repo.git_flow_inputs(cancellation)?;
    let entries = shared_file_entries(&inputs.config);
    repo.write_git_flow_shared_file(&entries)?;
    Ok(CommandOutput {
        stdout: format!("Save {} settings to .gitflow", entries.len()),
        ..CommandOutput::empty_success(COMMAND)
    })
}

#[cfg(test)]
mod tests;
