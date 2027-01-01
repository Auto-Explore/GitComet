//! The record of a Git Flow operation, kept per worktree beside `MERGE_HEAD`,
//! and the state files git-flow-next and git-flow AVH leave for a paused
//! finish.

use crate::domain::CommitId;
use crate::error::{Error, ErrorKind};
use crate::git_flow::inputs::{FlowStateFiles, ForeignStateFile};
use crate::git_flow::plan::{FlowCommand, FlowPlan};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The record format this build writes and reads.
const RECORD_VERSION: u32 = 1;
/// The git-flow-next action that is a finish.
const NEXT_FINISH_ACTION: &str = "finish";

/// Written before the first changing step and after each step, so a run cut
/// off anywhere can be continued or aborted. It stays after the run
/// finishes, holding what Undo needs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowOperationRecord {
    pub version: u32,
    pub plan: FlowPlan,
    /// The first step not yet done.
    pub next_step: usize,
    pub pause: Option<FlowPause>,
    /// Each branch a step can move: where it was before the first step and
    /// where the run has left it so far.
    pub branches: Vec<BranchPosition>,
    /// The target's tip just before a squash, for its done check and Abort.
    pub squash_base: Option<CommitId>,
    pub squash_tree: Option<CommitId>,
    pub squash_message_hash: Option<[u8; 32]>,
    pub squash_paths: Option<Vec<PathBuf>>,
    pub created_tag: Option<CreatedTag>,
    pub tag_object: Option<CommitId>,
    /// The deleted branch's `gitflow.branch.<branch>.base`.
    pub deleted_base: Option<String>,
    pub deleted_managed: Option<String>,
    /// The push reached the remote.
    pub pushed: bool,
    /// The branch's worktree the run removed, which Undo can't bring back.
    pub removed_worktree: Option<PathBuf>,
    /// The branch restore Abort journalled before applying it.
    pub restoring: Option<Vec<BranchPosition>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingGit {
    Idle,
    Merge(CommitId),
    Rebase {
        branch: String,
        original: CommitId,
        onto: CommitId,
    },
    Squash,
    Other,
}

/// Why a run stopped before its last step.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowPause {
    /// Git still has a merge in progress, possibly with all conflicts resolved.
    Merge,
    Rebase,
    /// A pending squash has a prepared message but no merge head.
    Squash,
    /// Every local step is done and the push failed; nothing reached the
    /// remote.
    Push,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BranchPosition {
    pub branch: String,
    pub original: CommitId,
    /// `None` once the branch is deleted.
    pub current: Option<CommitId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatedTag {
    pub name: String,
    /// The commit the tag names.
    pub target: CommitId,
}

impl FlowOperationRecord {
    /// A record of `plan` before its first step, with where each branch it
    /// can move is now.
    pub fn new(plan: FlowPlan, original: Vec<(String, CommitId)>) -> Self {
        Self {
            version: RECORD_VERSION,
            plan,
            next_step: 0,
            pause: None,
            branches: original
                .into_iter()
                .map(|(branch, tip)| BranchPosition {
                    branch,
                    current: Some(tip.clone()),
                    original: tip,
                })
                .collect(),
            squash_base: None,
            squash_tree: None,
            squash_message_hash: None,
            squash_paths: None,
            created_tag: None,
            tag_object: None,
            deleted_base: None,
            deleted_managed: None,
            pushed: false,
            removed_worktree: None,
            restoring: None,
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let record: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if record.version != RECORD_VERSION {
            return Err(format!("unknown record version {}", record.version));
        }
        if record.next_step > record.plan.steps.len() {
            return Err(format!("step {} is past the plan's end", record.next_step));
        }
        Ok(record)
    }

    pub fn to_json(&self) -> crate::services::Result<String> {
        serde_json::to_string_pretty(self).map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "write the Git Flow operation record: {error}"
            )))
        })
    }

    /// Each branch the run has moved from where it was.
    pub fn moved_positions(&self) -> impl Iterator<Item = &BranchPosition> {
        self.branches
            .iter()
            .filter(|position| position.current.as_ref() != Some(&position.original))
    }

    /// Each branch the run has moved from where it was, by name.
    pub fn moved_branches(&self) -> Vec<String> {
        self.moved_positions()
            .map(|position| position.branch.clone())
            .collect()
    }

    /// Steps remain, or the run paused; Continue and Abort apply.
    pub fn is_unfinished(&self) -> bool {
        self.pause.is_some() || self.next_step < self.plan.steps.len()
    }
}

/// git-flow-next's `gitflow/state/merge.json`, read loosely: only the fields
/// a finish uses, with empty strings read as absent.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NextMergeState {
    pub action: String,
    pub branch_type: String,
    pub current_step: String,
    pub parent_branch: String,
    pub merge_strategy: String,
    pub full_branch_name: String,
    #[serde(deserialize_with = "branch_list")]
    pub child_branches: Vec<String>,
    #[serde(deserialize_with = "branch_list")]
    pub updated_branches: Vec<String>,
    pub current_child_branch: String,
    pub child_strategies: std::collections::BTreeMap<String, String>,
    #[serde(deserialize_with = "non_empty")]
    pub squash_message: Option<String>,
    #[serde(deserialize_with = "non_empty")]
    pub merge_message: Option<String>,
    #[serde(deserialize_with = "non_empty")]
    pub update_message: Option<String>,
    pub should_tag: bool,
    #[serde(deserialize_with = "non_empty")]
    pub tag_name: Option<String>,
    #[serde(deserialize_with = "non_empty")]
    pub tag_message: Option<String>,
    pub should_sign: bool,
    #[serde(deserialize_with = "non_empty")]
    pub signing_key: Option<String>,
    pub no_verify: bool,
}

fn branch_list<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(deserializer)?.unwrap_or_default())
}

fn non_empty<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.filter(|value| !value.is_empty()))
}

impl NextMergeState {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map_err(|error| error.to_string())
    }
}

/// AVH's `.gitflow/MERGE_BASE` holds the branch a feature was merging into.
pub fn parse_avh_merge_base(bytes: &[u8]) -> Option<String> {
    let target = String::from_utf8_lossy(bytes)
        .lines()
        .next()?
        .trim()
        .to_owned();
    (!target.is_empty()).then_some(target)
}

/// A paused-finish state file in this worktree's git directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateFile {
    /// This app's own record.
    Own,
    Foreign(ForeignStateFile),
}

/// The state file that can't be read, and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnreadableState {
    pub file: StateFile,
    pub message: String,
}

/// A finish that stopped part-way in this worktree. Only a state file marks
/// one; a merge alone never does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PausedOperation {
    Own {
        command: FlowCommand,
        pause: Option<FlowPause>,
        /// The branches the run has moved so far, which Abort puts back.
        moved: Vec<String>,
        /// The tag the run created, which Abort deletes.
        tag: Option<String>,
    },
    /// An Abort of this app's own command stopped after journalling its
    /// branch restore, so only Abort may go on.
    Aborting {
        command: FlowCommand,
    },
    GitFlowNext(Box<NextMergeState>),
    /// AVH names only the target; the branch is the one being merged.
    Avh {
        target: String,
    },
}

impl PausedOperation {
    /// Whether Git's merge, rebase or squash in progress is the paused
    /// command's own, so Git's Continue and Abort act on the command. A
    /// command paused at its push, at a failed step or in an abort holds
    /// none, and a Git operation beside it is the user's.
    pub fn holds_git_operation(&self) -> bool {
        match self {
            Self::Own { pause, .. } => matches!(
                pause,
                Some(FlowPause::Merge | FlowPause::Rebase | FlowPause::Squash)
            ),
            Self::GitFlowNext(_) | Self::Avh { .. } => true,
            Self::Aborting { .. } => false,
        }
    }

    /// The paused operation the state files record, this app's own first.
    /// `Err` names the first file that cannot be read.
    pub fn from_state_files(files: &FlowStateFiles) -> Result<Option<Self>, UnreadableState> {
        let unreadable = |file| move |message| UnreadableState { file, message };
        if let Some(bytes) = &files.own_operation {
            let record = FlowOperationRecord::parse(bytes).map_err(unreadable(StateFile::Own))?;
            if record.is_unfinished() {
                return Ok(Some(match record.restoring {
                    Some(_) => Self::Aborting {
                        command: record.plan.command,
                    },
                    None => Self::Own {
                        moved: record.moved_branches(),
                        tag: record.created_tag.map(|tag| tag.name),
                        command: record.plan.command,
                        pause: record.pause,
                    },
                }));
            }
        }
        if let Some(bytes) = &files.next_merge {
            let state = NextMergeState::parse(bytes)
                .map_err(unreadable(StateFile::Foreign(ForeignStateFile::NextMerge)))?;
            if state.action == NEXT_FINISH_ACTION && !state.full_branch_name.is_empty() {
                return Ok(Some(Self::GitFlowNext(Box::new(state))));
            }
        }
        Ok(files
            .avh_merge_base
            .as_deref()
            .and_then(parse_avh_merge_base)
            .map(|target| Self::Avh { target }))
    }
}

#[cfg(test)]
mod tests;
