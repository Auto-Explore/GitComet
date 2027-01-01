//! The engine. A fresh run re-reads the facts, stops when the plan no longer
//! matches the one the user confirmed, records the run, then runs its steps
//! in order. A step whose done check passes is skipped and the record is
//! saved after each step, so a run cut off anywhere can continue or abort.

use crate::domain::CommitId;
use crate::error::{Error, ErrorKind, GitFailure, GitFailureId};
use crate::git_flow::config::FlowConfig;
use crate::git_flow::facts::{FlowFacts, gather, open_sibling};
use crate::git_flow::hooks::{HookContext, script_output};
use crate::git_flow::inputs::{BASE, GitFlowInputs, MANAGED};
use crate::git_flow::plan::{FlowBlocker, FlowOptions, FlowPlan, FlowStep, WorktreeCleanup};
use crate::git_flow::record::{
    BranchPosition, FlowOperationRecord, FlowPause, PausedOperation, StateFile,
};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::git_flow::undo::{FinishUndo, UndoWithheld};
use crate::services::{
    BranchUpdate, CancellationToken, CommandOutput, GitRepository, RefUpdate, Result,
};
use crate::submodule_push::SubmodulePushGuard;
use std::path::{Path, PathBuf};

mod pending;
mod resume;
mod steps;

const COMMAND: &str = "git flow";

/// Why the engine refused to start or advance a command.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FlowRefusal {
    #[error("This repository is not set up for Git Flow.")]
    NotConfigured,
    /// The repository no longer gives the plan the user confirmed.
    #[error(
        "The repository changed since the preview. Open the dialog again to see the new steps."
    )]
    PlanChanged,
    #[error("{}", blockers_text(.0))]
    Blocked(Vec<FlowBlocker>),
    #[error("A Git Flow command is paused in this worktree. Continue or abort it first.")]
    OperationPaused,
    #[error("Another Git Flow command is running in this worktree. Wait for it to finish.")]
    OperationBusy,
    #[error(
        "The Git operation or worktree no longer matches this paused command. Check the active operation and local changes before recovering Git Flow."
    )]
    OperationChanged,
    #[error(
        "Git Flow cannot verify the squash commit. Check the result on the destination branch. Abort on a clean destination to keep the current commit and the topic branch."
    )]
    SquashChanged,
    #[error("The merge is incomplete. Check the destination branch before continuing Git Flow.")]
    MergeIncomplete,
    #[error(
        "Git Flow kept {branch} because {into} no longer contains the finish result. Check both branches before continuing or aborting."
    )]
    IntegrationMissing { branch: String, into: String },
    #[error(
        "The local ref {0} changed after Git Flow prepared the push. Check the local result before publishing it manually."
    )]
    PublicationChanged(String),
    #[error(
        "Pushing {0} would replace remote commits outside the confirmed plan. Review the remote changes and push manually."
    )]
    UnconfirmedForcePush(String),
    #[error("A Git Flow command is paused in {}. Continue or abort it there first.", .0.display())]
    WorktreePaused(PathBuf),
    #[error("No Git Flow command is paused in this worktree.")]
    NothingPaused,
    /// An Abort stopped after it began putting the branches back.
    #[error("An abort of this Git Flow command stopped part-way. Choose Abort again to finish it.")]
    AbortUnfinished,
    #[error(
        "Undo Finish was interrupted. Choose Undo Finish again to complete the restore before starting another Git Flow command."
    )]
    UndoUnfinished,
    #[error("The paused Git Flow command's record can't be read: {0}")]
    RecordUnreadable(String),
    /// The pre-hook failed, so nothing ran.
    #[error("{}", hook_failed_text(.hook, *.exit_code, .output))]
    HookFailed {
        hook: String,
        exit_code: Option<i32>,
        output: String,
    },
    /// A hook name that is not one plain file name, which could reach a
    /// script outside the hooks directory.
    #[error("Git Flow won't run the hook \"{name}\": a hook's name must be a plain file name.")]
    InvalidHookName { name: String },
    #[error("{0}")]
    UndoWithheld(UndoWithheld),
    #[error("There is no .gitflow file to take the settings from.")]
    NoSharedFile,
    /// AVH's state names the target only, and no topic branch is being
    /// merged into it.
    #[error("The paused finish into {target} doesn't say which branch it was finishing.")]
    PausedBranchUnknown { target: String },
}

fn blockers_text(blockers: &[FlowBlocker]) -> String {
    blockers
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn hook_failed_text(hook: &str, exit_code: Option<i32>, output: &str) -> String {
    let ended = match exit_code {
        Some(code) => format!("The hook {hook} stopped the command with exit code {code}."),
        None => format!("The hook {hook} stopped the command."),
    };
    if output.is_empty() {
        ended
    } else {
        format!("{ended}\n\n{output}")
    }
}

pub(crate) fn refused(refusal: FlowRefusal) -> Error {
    Error::new(ErrorKind::GitFlow(refusal))
}

fn blocked(blocker: FlowBlocker) -> Error {
    refused(FlowRefusal::Blocked(vec![blocker]))
}

fn withheld(reason: UndoWithheld) -> Error {
    refused(FlowRefusal::UndoWithheld(reason))
}

/// What a run did.
#[derive(Debug)]
pub enum FlowOutcome {
    Completed {
        output: CommandOutput,
        worktree_cleanup: Option<WorktreeCleanup>,
    },
    /// Every local step is done and only the push failed, so nothing reached
    /// the remote. The record is paused at the push: Continue retries it.
    PushFailed {
        local: CommandOutput,
        error: Error,
        worktree_cleanup: Option<WorktreeCleanup>,
    },
}

impl FlowOutcome {
    pub fn completed(output: CommandOutput) -> Self {
        Self::Completed {
            output,
            worktree_cleanup: None,
        }
    }

    pub fn worktree_cleanup(&self) -> Option<&WorktreeCleanup> {
        match self {
            Self::Completed {
                worktree_cleanup, ..
            }
            | Self::PushFailed {
                worktree_cleanup, ..
            } => worktree_cleanup.as_ref(),
        }
    }
}

/// The settings as the repository holds them now.
fn current_config(inputs: &GitFlowInputs) -> Result<FlowConfig> {
    FlowConfig::parse(&inputs.config)
        .config
        .ok_or_else(|| refused(FlowRefusal::NotConfigured))
}

/// This worktree's unfinished record; `None` when there is none or it
/// finished.
fn unfinished_record(inputs: &GitFlowInputs) -> Result<Option<FlowOperationRecord>> {
    Ok(own_record(inputs)?.filter(FlowOperationRecord::is_unfinished))
}

/// This worktree's record, finished or not; `None` when there is none.
fn own_record(inputs: &GitFlowInputs) -> Result<Option<FlowOperationRecord>> {
    let Some(bytes) = &inputs.state_files.own_operation else {
        return Ok(None);
    };
    FlowOperationRecord::parse(bytes)
        .map(Some)
        .map_err(|message| refused(FlowRefusal::RecordUnreadable(message)))
}

/// Refuses while a command is paused in this worktree.
pub(super) fn nothing_paused(inputs: &GitFlowInputs, sibling: Option<&Path>) -> Result<()> {
    if own_record(inputs)?
        .is_some_and(|record| record.restoring.is_some() && !record.is_unfinished())
    {
        return Err(refused(FlowRefusal::UndoUnfinished));
    }
    no_unfinished_command(inputs, sibling)
}

fn no_unfinished_command(inputs: &GitFlowInputs, sibling: Option<&Path>) -> Result<()> {
    match PausedOperation::from_state_files(&inputs.state_files) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(refused(match sibling {
            Some(path) => FlowRefusal::WorktreePaused(path.to_owned()),
            None => FlowRefusal::OperationPaused,
        })),
        Err(unreadable) => Err(refused(FlowRefusal::RecordUnreadable(unreadable.message))),
    }
}

/// Where each branch the plan can move is now.
fn original_positions(plan: &FlowPlan, facts: &FlowFacts) -> Vec<(String, CommitId)> {
    let mut positions: Vec<(String, CommitId)> = Vec::new();
    for branch in plan.steps.iter().filter_map(FlowStep::moved_branch) {
        if positions.iter().all(|(known, _)| known != branch)
            && let Some(local) = facts.branch(branch)
        {
            positions.push((branch.to_owned(), local.tip.clone()));
        }
    }
    positions
}

/// A squash's commit message: the one chosen, else the one Git prepared.
fn squash_message(repo: &dyn GitRepository, chosen: Option<&String>) -> Result<String> {
    match chosen {
        Some(message) => Ok(message.clone()),
        None => repo.prepared_squash_message(),
    }
}

/// A new worktree's path that already holds something. `git worktree add`
/// would refuse it only after the steps before it ran, so the run checks
/// before its first step.
fn worktree_path_taken(repo: &dyn GitRepository, plan: &FlowPlan) -> Result<Option<FlowBlocker>> {
    for path in plan.steps.iter().filter_map(FlowStep::new_worktree) {
        if !repo.worktree_path_available(path)? {
            return Ok(Some(FlowBlocker::WorktreePathTaken { path: path.clone() }));
        }
    }
    Ok(None)
}

/// Runs the pre-hook; one that fails stops the command before anything
/// changes. Returns what it printed.
fn run_pre_hook(
    repo: &dyn GitRepository,
    hook: &HookContext,
    cancellation: &CancellationToken,
) -> Result<Vec<CommandOutput>> {
    let request = hook.pre();
    let Some(output) = repo.run_git_flow_hook(&request, cancellation)? else {
        return Ok(Vec::new());
    };
    if output.exit_code != Some(0) {
        return Err(refused(FlowRefusal::HookFailed {
            hook: request.name,
            exit_code: output.exit_code,
            output: script_output(&output),
        }));
    }
    Ok(hook_outputs(&request.name, output))
}

/// A line naming the hook, then what it printed.
fn hook_outputs(name: &str, output: CommandOutput) -> Vec<CommandOutput> {
    vec![
        CommandOutput {
            stdout: format!("Run {name}"),
            ..CommandOutput::empty_success(COMMAND)
        },
        output,
    ]
}

/// Runs a confirmed plan under one operation lease. It rebuilds the plan from
/// freshly read local refs and stops, before anything changes, when it
/// differs from `confirmed` or a command is paused here.
pub fn execute(
    repo: &dyn GitRepository,
    options: &FlowOptions,
    confirmed: &FlowPlan,
    submodule_guard: SubmodulePushGuard,
    cancellation: &CancellationToken,
) -> Result<FlowOutcome> {
    execute_recording(
        repo,
        options,
        confirmed,
        submodule_guard,
        cancellation,
        || {},
    )
}

pub fn execute_recording(
    repo: &dyn GitRepository,
    options: &FlowOptions,
    confirmed: &FlowPlan,
    submodule_guard: SubmodulePushGuard,
    cancellation: &CancellationToken,
    recorded: impl FnOnce(),
) -> Result<FlowOutcome> {
    let _source_lease = repo.acquire_git_flow_lease()?;
    let destination = if let Some(path) = confirmed.command.finish_worktree()
        && path != &repo.spec().workdir
    {
        if !repo
            .list_worktrees(cancellation)?
            .iter()
            .any(|tree| tree.path == *path && !tree.bare && !tree.missing)
        {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        nothing_paused(&repo.git_flow_inputs(cancellation)?, None)?;
        Some(open_sibling(repo, path)?)
    } else {
        None
    };
    let _destination_lease = destination
        .as_deref()
        .map(GitRepository::acquire_git_flow_lease)
        .transpose()?;
    let repo = destination.as_deref().unwrap_or(repo);
    let inputs = repo.git_flow_inputs(cancellation)?;
    nothing_paused(&inputs, None)?;
    let config = current_config(&inputs)?;
    let facts = gather(repo, &config, &options.facts_request(), cancellation)?;
    match options.plan(&config, &facts) {
        Ok(plan) if plan == *confirmed => {}
        Ok(_) => return Err(refused(FlowRefusal::PlanChanged)),
        Err(blockers) => return Err(refused(FlowRefusal::Blocked(blockers))),
    }
    if let Some(taken) = worktree_path_taken(repo, confirmed)? {
        return Err(blocked(taken));
    }
    let hook = HookContext::of(&config, confirmed);
    let pre_hook = match &hook {
        Some(hook) => run_pre_hook(repo, hook, cancellation)?,
        None => Vec::new(),
    };
    let record = FlowOperationRecord::new(confirmed.clone(), original_positions(confirmed, &facts));
    let mut run = Run::new(repo, record, cancellation, hook);
    run.submodule_guard = submodule_guard;
    run.outputs = pre_hook;
    cancellation.check_cancelled()?;
    run.save()?;
    recorded();
    run.run_remaining()
}

/// Continues the command paused in this worktree: GitComet's own from its
/// record, or another tool's finish in resume mode. A merge in progress is
/// committed, a rebase continued and a paused squash committed first; then
/// the remaining steps run, each skipped when already done.
pub fn continue_operation(
    repo: &dyn GitRepository,
    submodule_guard: SubmodulePushGuard,
    cancellation: &CancellationToken,
) -> Result<FlowOutcome> {
    let _lease = repo.acquire_git_flow_lease()?;
    let inputs = repo.git_flow_inputs(cancellation)?;
    if let Some(record) = unfinished_record(&inputs)? {
        if record.restoring.is_some() {
            return Err(refused(FlowRefusal::AbortUnfinished));
        }
        let hook = FlowConfig::parse(&inputs.config)
            .config
            .and_then(|config| HookContext::of(&config, &record.plan));
        let mut run = Run::new(repo, record, cancellation, hook);
        run.submodule_guard = submodule_guard;
        run.resolve_pause()?;
        return run.run_remaining();
    }
    match PausedOperation::from_state_files(&inputs.state_files)
        .map_err(|unreadable| refused(FlowRefusal::RecordUnreadable(unreadable.message)))?
    {
        Some(PausedOperation::GitFlowNext(state)) => resume::resume(
            repo,
            &inputs,
            resume::Foreign::GitFlowNext(state),
            submodule_guard,
            cancellation,
        ),
        Some(PausedOperation::Avh { target }) => resume::resume(
            repo,
            &inputs,
            resume::Foreign::Avh { target },
            submodule_guard,
            cancellation,
        ),
        Some(PausedOperation::Own { .. } | PausedOperation::Aborting { .. }) | None => {
            Err(refused(FlowRefusal::NothingPaused))
        }
    }
}

/// Aborts the command paused in this worktree, in §5.4's order: abort Git's
/// operation in progress, put back every branch it moved that is still where
/// it left it, delete the tag it created and check out the branch it worked
/// on. Nothing reached the remote, since the push is the last step.
/// Another tool's paused finish records nothing to put back: its operation
/// in progress is aborted and its state file removed.
pub fn abort_operation(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let _lease = repo.acquire_git_flow_lease()?;
    let inputs = repo.git_flow_inputs(cancellation)?;
    let Some(record) = unfinished_record(&inputs)? else {
        return match PausedOperation::from_state_files(&inputs.state_files) {
            Ok(Some(PausedOperation::GitFlowNext(state))) => resume::abandon(
                repo,
                &inputs,
                resume::Foreign::GitFlowNext(state),
                cancellation,
            ),
            Ok(Some(PausedOperation::Avh { target })) => {
                resume::abandon(repo, &inputs, resume::Foreign::Avh { target }, cancellation)
            }
            Ok(_) => Err(refused(FlowRefusal::NothingPaused)),
            Err(unreadable) => Err(refused(FlowRefusal::RecordUnreadable(unreadable.message))),
        };
    };
    let mut run = Run::new(repo, record, cancellation, None);
    run.abort()?;
    Ok(CommandOutput::combine(COMMAND, &run.outputs))
}

/// Undoes the last finish in this worktree while [`FinishUndo`] allows it:
/// puts back every branch it moved and recreates the deleted branch in one
/// transaction, then restores that branch's `base` key, deletes the created
/// tag and checks the branch out. Hooks' side effects stay.
pub fn undo_finish(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let _lease = repo.acquire_git_flow_lease()?;
    let inputs = repo.git_flow_inputs(cancellation)?;
    no_unfinished_command(&inputs, None)?;
    let record = own_record(&inputs)?.ok_or_else(|| withheld(UndoWithheld::NoFinish))?;
    let mut run = Run::new(repo, record, cancellation, None);
    run.require_idle()?;
    run.undo()?;
    Ok(CommandOutput::combine(COMMAND, &run.outputs))
}

/// Deletes the paused-finish state file that can't be read, so an unreadable
/// record never blocks Git Flow; another tool's readable state stays for
/// Continue or Abort. Nothing is put back. A readable paused finish is
/// refused: Abort puts its branches back.
pub fn discard_unreadable_record(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let _lease = repo.acquire_git_flow_lease()?;
    let inputs = repo.git_flow_inputs(cancellation)?;
    let unreadable = match PausedOperation::from_state_files(&inputs.state_files) {
        Ok(Some(_)) => return Err(refused(FlowRefusal::OperationPaused)),
        Ok(None) => return Err(refused(FlowRefusal::NothingPaused)),
        Err(unreadable) => unreadable,
    };
    match unreadable.file {
        StateFile::Own => repo.store_git_flow_operation(None)?,
        StateFile::Foreign(file) => repo.clear_foreign_git_flow_state(&[file])?,
    }
    Ok(CommandOutput {
        stdout: "Discard the unreadable Git Flow record".to_owned(),
        ..CommandOutput::empty_success(COMMAND)
    })
}

/// What to do about a command paused at conflicts.
pub const PAUSED_AT_CONFLICTS: &str =
    "Resolve the conflicts, then choose Continue, or Abort to put the branches back.";

/// Git's conflict text says to commit or abort the merge; a paused command
/// goes on with Continue or Abort instead. Git's own output stays below.
fn paused_at_conflicts_error(error: &Error) -> Error {
    let ErrorKind::Git(failure) = error.kind() else {
        return error.clone();
    };
    let output = [failure.stdout(), failure.stderr()]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let detail = if output.is_empty() {
        PAUSED_AT_CONFLICTS.to_owned()
    } else {
        format!("{PAUSED_AT_CONFLICTS}\n\n{output}")
    };
    let mut paused = GitFailure::new(
        failure.command(),
        failure.id(),
        failure.exit_code(),
        failure.stdout().to_vec(),
        failure.stderr().to_vec(),
        Some(detail),
    );
    if let Some(outcome) = failure.auth_outcome() {
        paused = paused.with_auth_outcome(outcome.clone());
    }
    Error::new(ErrorKind::Git(paused))
}

/// How a journalled branch restore runs: fresh, or completing one an
/// earlier Abort or Undo was cut off in.
#[derive(Clone, Copy)]
enum Restore {
    Apply,
    Recover,
}

/// One run of a recorded plan.
struct Run<'a> {
    repo: &'a dyn GitRepository,
    record: FlowOperationRecord,
    cancellation: &'a CancellationToken,
    outputs: Vec<CommandOutput>,
    /// The post-hook runs once the local steps are done, before the push,
    /// or when a step fails without pausing; running it takes it, so one run
    /// never runs it twice.
    hook: Option<HookContext>,
    /// Checked before the push step; abort and undo only put old tips back.
    submodule_guard: SubmodulePushGuard,
}

impl<'a> Run<'a> {
    fn new(
        repo: &'a dyn GitRepository,
        record: FlowOperationRecord,
        cancellation: &'a CancellationToken,
        hook: Option<HookContext>,
    ) -> Self {
        Self {
            repo,
            record,
            cancellation,
            outputs: Vec::new(),
            hook,
            submodule_guard: SubmodulePushGuard::Check,
        }
    }

    /// Runs the post-hook with the command's exit code. Its own exit code is
    /// ignored, and so is a script that can't start: the command is over.
    fn post_hook(&mut self, exit_code: i32) {
        let Some(request) = self.hook.take().map(|hook| hook.post(exit_code)) else {
            return;
        };
        if let Ok(Some(output)) = self.repo.run_git_flow_hook(&request, self.cancellation) {
            self.outputs.extend(hook_outputs(&request.name, output));
        }
    }

    fn save(&self) -> Result<()> {
        self.repo
            .store_git_flow_operation(Some(&self.record.to_json()?))
    }

    fn note(&mut self, text: String) {
        self.outputs.push(CommandOutput {
            stdout: text,
            ..CommandOutput::empty_success(COMMAND)
        });
    }

    /// Runs the steps left. A step that fails without pausing runs the
    /// post-hook with exit code 1; a pause at conflicts runs none, since the
    /// command is not over until Continue or Abort.
    fn run_remaining(mut self) -> Result<FlowOutcome> {
        let first = self.record.next_step;
        let ended = self.run_steps();
        if ended.is_err() && self.record.pause.is_none() {
            self.post_hook(1);
        }
        let paused_at_conflicts = self
            .record
            .pause
            .is_some_and(|pause| pause != FlowPause::Push)
            && (matches!(&ended, Err(error) if matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::StoppedAtConflicts))
                || self.repo.status(self.cancellation).is_ok_and(|status| {
                    status
                        .staged
                        .iter()
                        .chain(status.unstaged.iter())
                        .any(|file| file.conflict.is_some())
                }));
        let worktree_cleanup = self.record.plan.steps[first..self.record.next_step]
            .iter()
            .find_map(FlowStep::worktree_cleanup);
        match ended {
            Ok(()) => Ok(FlowOutcome::Completed {
                output: CommandOutput::combine(COMMAND, &self.outputs),
                worktree_cleanup,
            }),
            Err(error) if self.record.pause == Some(FlowPause::Push) => {
                Ok(FlowOutcome::PushFailed {
                    local: CommandOutput::combine(COMMAND, &self.outputs),
                    error,
                    worktree_cleanup,
                })
            }
            Err(error) if paused_at_conflicts => Err(paused_at_conflicts_error(&error)),
            Err(error) => Err(error),
        }
    }

    fn run_steps(&mut self) -> Result<()> {
        while let Some(step) = self.record.plan.steps.get(self.record.next_step).cloned() {
            self.cancellation.check_cancelled()?;
            if !self.is_done(&step)? {
                self.note(step.describe());
                if let Err(error) = self.run_step(&step) {
                    self.record.pause = self.pause_for(&step)?;
                    self.save()?;
                    return Err(error);
                }
            }
            self.record.next_step += 1;
            self.track(&step)?;
            self.save()?;
            if !matches!(step, FlowStep::Push { .. }) && self.local_steps_done() {
                self.post_hook(0);
            }
        }
        Ok(())
    }

    /// Only the push, which comes last, is left, so a retried push never
    /// runs the post-hook again.
    fn local_steps_done(&self) -> bool {
        self.record
            .plan
            .steps
            .get(self.record.next_step)
            .is_none_or(|next| matches!(next, FlowStep::Push { .. }))
    }

    /// Records where the step left the branch it moves.
    fn track(&mut self, step: &FlowStep) -> Result<()> {
        if let FlowStep::AddWorktree { branch, .. } = step {
            self.repo.apply_git_flow_config(&[ConfigEdit::Set {
                key: FlowKey::worktree(branch, MANAGED),
                value: crate::git_flow::inputs::GIT_TRUE.to_owned(),
            }])?;
        }
        if let FlowStep::RemoveWorktree { branch, .. } = step {
            self.repo.apply_git_flow_config(&[ConfigEdit::Unset {
                key: FlowKey::worktree(branch, MANAGED),
            }])?;
        }
        if matches!(step, FlowStep::Squash { .. }) {
            self.record.squash_base = None;
            self.record.squash_tree = None;
            self.record.squash_message_hash = None;
            self.record.squash_paths = None;
        }
        if let FlowStep::DeleteBranch { branch } = step {
            crate::git_flow::branch_keys::clear_branch_keys(
                self.repo,
                &[branch],
                self.cancellation,
            )?;
        }
        if let FlowStep::Tag { tag, .. } = step {
            self.record.tag_object = self.repo.git_flow_tag_object(tag)?;
        }
        let Some(branch) = step.moved_branch() else {
            return Ok(());
        };
        let tip = self.tip(branch)?;
        if let Some(position) = self
            .record
            .branches
            .iter_mut()
            .find(|position| position.branch == branch)
        {
            position.current = tip;
        }
        Ok(())
    }

    fn abort(&mut self) -> Result<()> {
        let (restoring, restore) = match self.record.restoring.clone() {
            Some(restoring) => {
                self.require_idle()?;
                (restoring, Restore::Recover)
            }
            None => {
                self.abort_git_operation()?;
                let restoring = self.branches_to_restore()?;
                self.journal(&restoring)?;
                (restoring, Restore::Apply)
            }
        };
        self.put_back(&restoring, restore)
    }

    /// Puts back every branch the completed finish moved, refusing when one
    /// moved since, then as Abort does after that.
    fn undo(&mut self) -> Result<()> {
        let undo = FinishUndo::of(&self.record).map_err(withheld)?;
        if let Some(restoring) = self.record.restoring.clone() {
            return self.put_back(&restoring, Restore::Recover);
        }
        let mut tips = Vec::with_capacity(undo.moved.len());
        for position in &undo.moved {
            tips.push((position.branch.as_str(), self.tip(&position.branch)?));
        }
        undo.moved_since(|branch| {
            tips.iter()
                .find(|(known, _)| *known == branch)
                .and_then(|(_, tip)| tip.as_ref())
        })
        .map_err(withheld)?;
        self.journal(&undo.moved)?;
        self.put_back(&undo.moved, Restore::Apply)
    }

    /// Saves the branch restore before applying it, as the transaction
    /// requires.
    fn journal(&mut self, restoring: &[BranchPosition]) -> Result<()> {
        self.record.restoring = Some(restoring.to_vec());
        self.save()
    }

    /// Applies or completes the journalled branch restore, then deletes the
    /// created tag, restores the recreated branch's flow settings, checks the
    /// branch out and clears the record.
    fn put_back(&mut self, restoring: &[BranchPosition], restore: Restore) -> Result<()> {
        let updates = self.restore_updates(restoring)?;
        if !updates.is_empty() {
            let output = match restore {
                Restore::Apply => self.repo.apply_branch_updates_with_output(&updates)?,
                Restore::Recover => self.repo.recover_branch_updates_with_output(&updates)?,
            };
            self.outputs.push(output);
        }
        if let Some(created) = &self.record.created_tag
            && let Some(expected) = &self.record.tag_object
        {
            let removed = self.repo.delete_git_flow_tag(&created.name, expected)?;
            self.note(if removed {
                format!("Delete tag {}", created.name)
            } else {
                format!(
                    "Leave tag {} alone because it changed or was removed.",
                    created.name
                )
            });
        }
        // A branch still checked out in its own worktree stays there.
        if let Some(branch) = self.record.plan.command.abort_checkout().map(str::to_owned)
            && self.tip(&branch)?.is_some()
        {
            let recreated = restoring
                .iter()
                .any(|position| position.branch == branch && position.current.is_none());
            if recreated {
                self.restore_branch_keys(&branch)?;
            }
            if self.worktrees_of(&branch)?.is_empty() {
                self.repo.checkout_branch(&branch)?;
                self.note(format!("Check out {branch}"));
            }
        }
        self.repo.store_git_flow_operation(None)
    }

    fn restore_branch_keys(&self, branch: &str) -> Result<()> {
        let keys = [
            (FlowKey::branch(branch, BASE), &self.record.deleted_base),
            (
                FlowKey::worktree(branch, MANAGED),
                &self.record.deleted_managed,
            ),
        ];
        let edits = keys
            .into_iter()
            .filter_map(|(key, value)| value.clone().map(|value| ConfigEdit::Set { key, value }))
            .collect::<Vec<_>>();
        if !edits.is_empty() {
            self.repo.apply_git_flow_config(&edits)?;
        }
        Ok(())
    }

    /// The moved branches still where the run left them; the others are
    /// left alone and reported.
    fn branches_to_restore(&mut self) -> Result<Vec<BranchPosition>> {
        let mut restoring = Vec::new();
        for mut position in self.record.branches.clone() {
            let next = self.record.plan.steps.get(self.record.next_step);
            if matches!(next, Some(FlowStep::DeleteBranch { branch }) if *branch == position.branch)
                && self.tip(&position.branch)?.is_none()
            {
                position.current = None;
                restoring.push(position);
                continue;
            }
            if position.current.as_ref() == Some(&position.original) {
                continue;
            }
            if self.tip(&position.branch)? == position.current {
                restoring.push(position);
            } else {
                self.note(format!(
                    "Left {} where it is: it moved after Git Flow moved it.",
                    position.branch
                ));
            }
        }
        Ok(restoring)
    }

    fn restore_updates(&self, restoring: &[BranchPosition]) -> Result<Vec<BranchUpdate>> {
        restoring
            .iter()
            .map(|position| {
                Ok(BranchUpdate {
                    update: RefUpdate {
                        reference: format!("refs/heads/{}", position.branch),
                        expected: position.current.clone(),
                        new: position.original.clone(),
                    },
                    worktrees: self.worktrees_of(&position.branch)?,
                })
            })
            .collect()
    }
}
