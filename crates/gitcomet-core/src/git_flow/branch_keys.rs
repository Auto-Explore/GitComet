//! The keys Git Flow keeps per branch, `gitflow.branch.<branch>.base` and
//! `gitflow.worktree.<branch>.managed`, follow the branch through the plain
//! Rename branch and Delete branch.

use crate::git_flow::inputs::{BASE, GitFlowInputs, MANAGED};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{CancellationToken, GitRepository, Result};

/// The value Git reads for a key written without `=`.
const BARE_KEY_VALUE: &str = "true";

fn branch_keys(branch: &str) -> [FlowKey; 2] {
    [
        FlowKey::branch(branch, BASE),
        FlowKey::worktree(branch, MANAGED),
    ]
}

/// Sets each of `old`'s keys on `new` and unsets it on `old`.
pub fn rename_edits(inputs: &GitFlowInputs, old: &str, new: &str) -> Vec<ConfigEdit> {
    branch_keys(old)
        .into_iter()
        .zip(branch_keys(new))
        .filter_map(|(old_key, new_key)| {
            let value = inputs.value(&old_key)?;
            Some([
                ConfigEdit::Set {
                    key: new_key,
                    value: value.unwrap_or(BARE_KEY_VALUE).to_owned(),
                },
                ConfigEdit::Unset { key: old_key },
            ])
        })
        .flatten()
        .collect()
}

/// Unsets each key the branches have.
pub fn delete_edits(inputs: &GitFlowInputs, branches: &[&str]) -> Vec<ConfigEdit> {
    branches
        .iter()
        .flat_map(|branch| branch_keys(branch))
        .filter(|key| inputs.value(key).is_some())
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
    use crate::git_flow::inputs::{ConfigEntry, GitFlowInputs};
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
}
