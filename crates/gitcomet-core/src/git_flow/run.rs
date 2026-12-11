//! The engine: re-reads the facts, stops when the plan no longer matches the
//! one the user confirmed, then runs its steps in order.

use crate::error::{Error, ErrorKind};
use crate::git_flow::config::FlowConfig;
use crate::git_flow::facts::{FlowFacts, gather};
use crate::git_flow::plan::{FlowBlocker, FlowOptions, FlowPlan, FlowStep};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{
    BranchUpdate, CancellationToken, CommandOutput, GitRepository, RefUpdate, Result,
};

const COMMAND: &str = "git flow";

/// Why the engine stopped before changing anything.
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
}

fn blockers_text(blockers: &[FlowBlocker]) -> String {
    blockers
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn refused(refusal: FlowRefusal) -> Error {
    Error::new(ErrorKind::GitFlow(refusal))
}

/// The settings as the repository holds them now.
fn current_config(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<FlowConfig> {
    let inputs = repo.git_flow_inputs(cancellation)?;
    FlowConfig::parse(&inputs.config)
        .config
        .ok_or_else(|| refused(FlowRefusal::NotConfigured))
}

/// Rebuilds the plan from freshly read local refs; any difference from the
/// confirmed plan stops the run before anything changes.
fn admit(
    repo: &dyn GitRepository,
    options: &FlowOptions,
    confirmed: &FlowPlan,
    cancellation: &CancellationToken,
) -> Result<FlowFacts> {
    let config = current_config(repo, cancellation)?;
    let facts = gather(repo, &config, &options.facts_request(), cancellation)?;
    match options.plan(&config, &facts) {
        Ok(plan) if plan == *confirmed => Ok(facts),
        Ok(_) => Err(refused(FlowRefusal::PlanChanged)),
        Err(blockers) => Err(refused(FlowRefusal::Blocked(blockers))),
    }
}

fn run_step(repo: &dyn GitRepository, step: &FlowStep, facts: &FlowFacts) -> Result<CommandOutput> {
    match step {
        FlowStep::FastForward { branch, from, to } => {
            repo.apply_branch_updates_with_output(&[BranchUpdate {
                update: RefUpdate {
                    reference: format!("refs/heads/{branch}"),
                    expected: Some(from.clone()),
                    new: to.clone(),
                },
                worktrees: facts.worktrees_of(branch),
            }])
        }
        FlowStep::CreateBranch { branch, at, .. } => {
            repo.create_branch(branch, at)?;
            Ok(CommandOutput::empty_success(COMMAND))
        }
        FlowStep::RecordBase { branch, base } => {
            repo.apply_git_flow_config(&[ConfigEdit::Set {
                key: FlowKey::branch(branch, "base"),
                value: base.clone(),
            }])?;
            Ok(CommandOutput::empty_success(COMMAND))
        }
        FlowStep::Checkout { branch } => {
            repo.checkout_branch(branch)?;
            Ok(CommandOutput::empty_success(COMMAND))
        }
    }
}

/// Runs a confirmed plan under one operation lease. The pre-flow hook runs
/// after admission and the post-flow hook after the last step.
pub fn execute(
    repo: &dyn GitRepository,
    options: &FlowOptions,
    confirmed: &FlowPlan,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let _lease = repo.acquire_operation_lease()?;
    let facts = admit(repo, options, confirmed, cancellation)?;
    let mut outputs = Vec::with_capacity(confirmed.steps.len() * 2);
    for step in &confirmed.steps {
        cancellation.check_cancelled()?;
        outputs.push(CommandOutput {
            stdout: step.describe(),
            ..CommandOutput::empty_success(COMMAND)
        });
        outputs.push(run_step(repo, step, &facts)?);
    }
    Ok(CommandOutput::combine(COMMAND, &outputs))
}
