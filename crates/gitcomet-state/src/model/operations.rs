//! Git operations in progress or awaiting follow-up: clone, commands, hooks.

use super::Loadable;
use gitcomet_core::git_operation::{GitOperationId, GitOutputStream, HookExecutionId};
use gitcomet_core::services::{ForcePushLease, InteractiveRebaseEntry};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// What a clone takes beyond the address and the destination. The default is
/// what plain `git clone` does.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloneOptions {
    /// The branch to check out in place of the remote's default.
    pub branch: Option<String>,
    /// Fetch the history of that one branch only.
    pub single_branch: bool,
    /// Truncate history to this many commits.
    pub depth: Option<std::num::NonZeroU32>,
    pub no_tags: bool,
    /// The remote's name in place of `origin`.
    pub remote_name: Option<String>,
    /// Not an argument of the clone. Once the cloned repository is open its
    /// submodules are updated as a step of their own, through the trust
    /// prompt and the remote URL policy every submodule update goes through.
    pub update_submodules: bool,
}

/// One clone: where from, where to and how. It travels whole from the
/// dialog to the Git command and back, so a retry after a login prompt is
/// the same clone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloneRequest {
    pub url: String,
    pub dest: PathBuf,
    pub options: CloneOptions,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloneOpState {
    pub url: Arc<str>,
    pub dest: Arc<PathBuf>,
    pub status: CloneOpStatus,
    pub progress: CloneProgressMeter,
    pub seq: u64,
    pub output_tail: VecDeque<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleAddProgressState {
    pub url: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloneProgressStage {
    Loading,
    RemoteObjects,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CloneProgressMeter {
    pub stage: CloneProgressStage,
    pub percent: u8,
}

impl Default for CloneProgressMeter {
    fn default() -> Self {
        Self {
            stage: CloneProgressStage::Loading,
            percent: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CloneOpStatus {
    Running,
    Cancelling,
    WaitingForAuthentication,
    FinishedOk,
    Cancelled,
    FinishedErr(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandLogEntry {
    pub source: super::CommandSource,
    pub time: SystemTime,
    pub ok: bool,
    pub kind: CommandLogKind,
    pub command: String,
    pub summary: String,
    /// Shared and capped: the log is deep-copied on every store dispatch
    /// (copy-on-write state), so owned per-entry output turned every message
    /// into a memcpy of up to 200 command transcripts.
    pub stdout: Arc<str>,
    pub stderr: Arc<str>,
    /// Whether finishing this command is worth telling the user about. Routine,
    /// user-initiated edits announce themselves through the change they make —
    /// a toast per staged line is noise — but they still belong in the log.
    /// Failures are surfaced unless a prompt handles them.
    pub announce_success: bool,
    /// This failed attempt is recoverable through a prompt (authentication, or
    /// forcing a refused worktree removal). Retain its output for diagnostics
    /// without announcing a terminal failure, even after the prompt has been
    /// submitted or dismissed.
    pub handled_by_prompt: bool,
    /// Preserve the failure category for typed recovery actions in the UI.
    pub failure_id: Option<gitcomet_core::error::GitFailureId>,
    /// The hook-activity entry that owns user-facing reporting for this
    /// command. When present, the UI does not also show the generic command
    /// completion toast/banner.
    pub hook_operation_id: Option<GitOperationId>,
}

impl CommandLogEntry {
    pub fn git_flow_paused(&self) -> bool {
        self.kind == CommandLogKind::GitFlowPushFailed
            || (self.kind == CommandLogKind::GitFlow
                && self.failure_id == Some(gitcomet_core::error::GitFailureId::StoppedAtConflicts))
    }

    pub fn git_flow_completed(&self) -> bool {
        self.ok
            && matches!(
                self.kind,
                CommandLogKind::GitFlow | CommandLogKind::GitFlowUndoableFinish
            )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandLogKind {
    Pull,
    GitFlow,
    /// A Git Flow finish whose local steps are done and whose push failed.
    GitFlowPushFailed,
    /// A Git Flow finish that Undo can reverse.
    GitFlowUndoableFinish,
    /// A clean-up that deleted commits no other branch has. Its message is the
    /// only place that names them.
    CommitsLost,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitHookOperationStatus {
    Running,
    Cancelling,
    Succeeded,
    SucceededWithHookFailure,
    Failed,
    Cancelled,
    TimedOut,
}

impl GitHookOperationStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitHookRunStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitHookRun {
    pub id: HookExecutionId,
    pub name: String,
    pub status: GitHookRunStatus,
    pub exit_code: Option<i32>,
    pub duration: Option<Duration>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitHookOutputChunk {
    pub stream: GitOutputStream,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitHookOperation {
    pub id: GitOperationId,
    pub label: String,
    /// Single-line, user-facing context for the operation that invoked these
    /// hooks, such as a commit subject or branch/remote direction.
    pub context: Option<String>,
    pub time: SystemTime,
    pub duration: Option<Duration>,
    pub status: GitHookOperationStatus,
    /// A prompt owns feedback for this failed attempt. Persist this on the
    /// attempt so a later retry cannot revive its notice.
    pub handled_by_prompt: bool,
    pub hooks: Vec<GitHookRun>,
    pub output: Arc<VecDeque<GitHookOutputChunk>>,
    pub output_bytes: usize,
    pub output_truncated: bool,
    pub latest_line: String,
    pub command: Option<Arc<str>>,
    /// An explicit command requested activity before producing any output.
    pub command_started: bool,
    /// Latest large-file transfer progress, when the operation moved content.
    pub transfer: Option<gitcomet_core::git_operation::TransferProgress>,
    /// Shown as a progress card while it runs (fetch, pull, maintenance,
    /// cleaning up branches).
    pub progress_lane: bool,
    /// The newest meter git printed, or one GitComet measured itself.
    pub progress: Option<gitcomet_core::git_progress::GitProgressMeter>,
}

impl GitHookOperation {
    pub fn has_hooks(&self) -> bool {
        !self.hooks.is_empty()
    }

    /// Explicit commands must expose cancellation even while silent.
    pub fn is_reportable(&self) -> bool {
        self.command_started || self.has_hooks() || self.transfer.is_some()
    }

    pub fn has_activity_details(&self) -> bool {
        self.is_reportable() || self.command.is_some()
    }

    pub fn active_hook_name(&self) -> Option<&str> {
        self.hooks
            .iter()
            .rev()
            .find(|hook| hook.status == GitHookRunStatus::Running)
            .map(|hook| hook.name.as_str())
    }

    pub fn combined_output(&self) -> String {
        let mut output = String::new();
        if self.output_truncated {
            output.push_str("[Earlier output was truncated]\n");
        }
        for chunk in self.output.iter() {
            output.push_str(&chunk.text);
        }
        output
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitOperationOuterOutcome {
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
}

/// A commit or amend as the commit form asked for it; kept for an auth retry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitRequest {
    pub message: String,
    pub amend: bool,
    pub push_after_commit: bool,
    /// Kept by the push after this commit.
    pub hooks: gitcomet_core::services::GitHooks,
}

/// Changes to tracked files in first-level submodules that a commit stashes
/// first, under `message`, instead of leaving them behind unrecorded.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SubmoduleShelve {
    pub paths: Vec<std::path::PathBuf>,
    pub message: String,
}

/// The plan is shared, so a state snapshot copies no entries or messages.
#[derive(Clone, Debug)]
pub struct InteractiveRebaseSetup {
    pub base: String,
    pub entries: Loadable<Arc<Vec<InteractiveRebaseEntry>>>,
}

/// The plan is shared, so a state snapshot copies no entries or messages.
#[derive(Clone, Debug)]
pub struct InteractiveCherryPickSetup {
    pub entries: Arc<Vec<InteractiveRebaseEntry>>,
    pub source_colors: Arc<Vec<(String, u8)>>,
    /// Full commit messages are loaded separately from the subject-only log
    /// entries. The editor must not expose rewording or start the operation
    /// until this is `Ready`, otherwise saving a reword can truncate a body.
    pub full_messages: Loadable<()>,
}

/// Deferred context for authentication retries, confirmed force pushes and
/// queued large-file commands.
#[derive(Clone, Debug, Default)]
pub struct RepoPendingState {
    /// Switching tabs cancelled a snapshot read. Resume it on activation.
    pub(crate) git_flow_reload: bool,
    pub(crate) git_flow_finish: Option<Box<crate::msg::GitFlowCommandKind>>,
    /// The repository was cloned with its submodules asked for: update them
    /// once it has opened.
    pub(crate) update_submodules: bool,
    pub commit_retry: Option<CommitRequest>,
    pub force_push_lease: Option<ForcePushLease>,
    /// Annex operations waiting for a conflicting pull or push to finish.
    pub(crate) large_file_commands: std::collections::VecDeque<PendingLargeFileCommand>,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingLargeFileCommand {
    pub command: gitcomet_core::large_files::LargeFileCommand,
    pub auth: Option<gitcomet_core::auth::StagedGitAuth>,
}

#[derive(Clone, Debug)]
pub struct TagPushPreviewState {
    pub request: gitcomet_core::tag_push::TagPushRequest,
    pub generation: u64,
    pub cancellation: gitcomet_core::services::CancellationToken,
    pub result: Loadable<Arc<gitcomet_core::tag_push::TagPushPreview>>,
}
