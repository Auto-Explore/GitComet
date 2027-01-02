//! The keys Git Flow keeps per branch, `gitflow.branch.<branch>.base` and
//! `gitflow.worktree.<branch>.managed`, follow the branch through the plain
//! Rename branch and Delete branch. Only the repository's own config holds
//! them: a value elsewhere is neither moved nor taken for one.

use crate::git_flow::inputs::{BASE, GIT_TRUE, GitFlowInputs, MANAGED};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{CancellationToken, GitRepository, Result};

pub fn branch_keys(branch: &str) -> [FlowKey; 2] {
    [
        FlowKey::branch(branch, BASE),
        FlowKey::worktree(branch, MANAGED),
    ]
}

/// Sets each of `old`'s keys on `new` and unsets it on `old`.
pub fn rename_edits(inputs: &GitFlowInputs, old: &str, new: &str) -> Vec<ConfigEdit> {
    let mut edits = Vec::new();
    if old != new {
        for (old_key, new_key) in branch_keys(old).into_iter().zip(branch_keys(new)) {
            if let Some(value) = inputs.local_value(&old_key) {
                edits.push(ConfigEdit::Set {
                    key: new_key,
                    value: value.unwrap_or(GIT_TRUE).to_owned(),
                });
                edits.push(ConfigEdit::Unset { key: old_key });
            } else if inputs.local_value(&new_key).is_some() {
                edits.push(ConfigEdit::Unset { key: new_key });
            }
        }
    }
    edits
}

/// Unsets each key the branches have.
pub fn delete_edits(inputs: &GitFlowInputs, branches: &[&str]) -> Vec<ConfigEdit> {
    branches
        .iter()
        .flat_map(|branch| branch_keys(branch))
        .filter(|key| inputs.local_value(key).is_some())
        .map(|key| ConfigEdit::Unset { key })
        .collect()
}

/// After a rename: moves the branch's keys to its new name.
pub fn move_branch_keys(
    repo: &dyn GitRepository,
    old: &str,
    new: &str,
    cancellation: &CancellationToken,
) -> Result<()> {
    apply(repo, |inputs| rename_edits(inputs, old, new), cancellation)
}

/// After a delete: removes the branches' keys.
pub fn clear_branch_keys(
    repo: &dyn GitRepository,
    branches: &[&str],
    cancellation: &CancellationToken,
) -> Result<()> {
    apply(repo, |inputs| delete_edits(inputs, branches), cancellation)
}

/// Writes config only when a branch has keys, so other branches cost a read.
fn apply(
    repo: &dyn GitRepository,
    edits: impl FnOnce(&GitFlowInputs) -> Vec<ConfigEdit>,
    cancellation: &CancellationToken,
) -> Result<()> {
    let edits = edits(&repo.git_flow_inputs(cancellation)?);
    if edits.is_empty() {
        return Ok(());
    }
    repo.apply_git_flow_config(&edits)
}

#[cfg(test)]
mod tests {
    use crate::git_flow::branch_keys::{delete_edits, rename_edits};
    use crate::git_flow::inputs::{ConfigEntry, ConfigScope, GitFlowInputs};
    use crate::git_flow::settings::{ConfigEdit, FlowKey};

    fn inputs(entries: &[(&str, Option<&str>)]) -> GitFlowInputs {
        GitFlowInputs {
            config: entries
                .iter()
                .map(|(key, value)| ConfigEntry::new(*key, *value))
                .collect(),
            ..GitFlowInputs::default()
        }
    }

    #[test]
    fn test_rename_edits_move_only_the_keys_the_branch_has() {
        let inputs = inputs(&[
            ("gitflow.branch.feature/x.base", Some("main")),
            ("gitflow.branch.feature/x.base", Some("develop")),
            ("gitflow.worktree.feature/x.managed", None),
            ("gitflow.branch.feature/other.base", Some("develop")),
        ]);
        assert_eq!(
            rename_edits(&inputs, "feature/x", "feature/y"),
            vec![
                ConfigEdit::Set {
                    key: FlowKey::branch("feature/y", "base"),
                    value: "develop".to_owned(),
                },
                ConfigEdit::Unset {
                    key: FlowKey::branch("feature/x", "base"),
                },
                ConfigEdit::Set {
                    key: FlowKey::worktree("feature/y", "managed"),
                    value: "true".to_owned(),
                },
                ConfigEdit::Unset {
                    key: FlowKey::worktree("feature/x", "managed"),
                },
            ]
        );
        assert_eq!(rename_edits(&inputs, "wip", "wip2"), Vec::new());
    }

    #[test]
    fn test_delete_edits_unset_each_key_the_branches_have() {
        let inputs = inputs(&[
            ("gitflow.branch.feature/x.base", Some("develop")),
            ("gitflow.worktree.feature/y.managed", Some("true")),
        ]);
        assert_eq!(
            delete_edits(&inputs, &["feature/x", "feature/y", "wip"]),
            vec![
                ConfigEdit::Unset {
                    key: FlowKey::branch("feature/x", "base"),
                },
                ConfigEdit::Unset {
                    key: FlowKey::worktree("feature/y", "managed"),
                },
            ]
        );
    }

    #[test]
    fn test_keys_outside_the_local_config_are_neither_moved_nor_unset() {
        let inputs = GitFlowInputs {
            config: vec![
                ConfigEntry::scoped(
                    "gitflow.worktree.feature/x.managed",
                    Some("true"),
                    ConfigScope::Global,
                ),
                ConfigEntry::scoped(
                    "gitflow.branch.feature/x.base",
                    Some("develop"),
                    ConfigScope::System,
                ),
            ],
            ..GitFlowInputs::default()
        };
        assert_eq!(rename_edits(&inputs, "feature/x", "feature/y"), Vec::new());
        assert_eq!(delete_edits(&inputs, &["feature/x"]), Vec::new());
    }
}
