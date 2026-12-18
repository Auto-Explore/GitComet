use super::plan::{FlowPlan, FlowStep, UpdateSource};
use crate::domain::CommitId;
use crate::services::MergeFastForward;
use rustc_hash::FxHashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowPrediction {
    Clean,
    Conflicts {
        paths: Vec<PathBuf>,
        commit: Option<CommitId>,
    },
    DependsOnResolution,
    CannotFastForward,
    Unavailable(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MergeInput {
    Commit(CommitId),
    ResultOf(usize),
    Missing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckMethod {
    Merge(MergeFastForward),
    Squash,
    Rebase,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FlowCheck {
    pub step: usize,
    pub action: CheckAction,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckAction {
    FastForward(String),
    NewWorktree(PathBuf),
    Merge {
        method: CheckMethod,
        source: MergeInput,
        target: MergeInput,
    },
}

pub fn plan_checks(plan: &FlowPlan) -> Vec<FlowCheck> {
    let mut tips: FxHashMap<_, _> = plan
        .reads
        .iter()
        .map(|read| (&read.branch, MergeInput::Commit(read.tip.clone())))
        .collect();
    let mut tags = FxHashMap::default();
    let mut checks = Vec::new();
    for (step, action) in plan.steps.iter().enumerate() {
        let tip = |name| tips.get(name).cloned().unwrap_or(MergeInput::Missing);
        let (source, target, method) = match action {
            FlowStep::FastForward { branch, to, .. } => {
                checks.push(FlowCheck {
                    step,
                    action: CheckAction::FastForward(branch.clone()),
                });
                tips.insert(branch, MergeInput::Commit(to.clone()));
                continue;
            }
            FlowStep::AddWorktree { path, .. } => {
                checks.push(FlowCheck {
                    step,
                    action: CheckAction::NewWorktree(path.clone()),
                });
                continue;
            }
            FlowStep::Tag { tag, on, .. } => {
                tags.insert(tag, tip(on));
                continue;
            }
            FlowStep::Rebase { branch, onto, .. } => (tip(onto), branch, CheckMethod::Rebase),
            FlowStep::Merge {
                branch,
                into,
                fast_forward,
                ..
            } => (tip(branch), into, CheckMethod::Merge(*fast_forward)),
            FlowStep::Squash { branch, into, .. } => (tip(branch), into, CheckMethod::Squash),
            FlowStep::Update { branch, source, .. } => {
                let from = match source {
                    UpdateSource::Tag(tag) => tags.get(tag).cloned().unwrap_or(MergeInput::Missing),
                    UpdateSource::Branch(name) => tip(name),
                };
                (from, branch, CheckMethod::Merge(MergeFastForward::Never))
            }
            FlowStep::CreateBranch { .. }
            | FlowStep::RecordBase { .. }
            | FlowStep::Checkout { .. }
            | FlowStep::RemoveWorktree { .. }
            | FlowStep::DetachWorktree { .. }
            | FlowStep::DeleteBranch { .. }
            | FlowStep::Push { .. } => continue,
        };
        let check = FlowCheck {
            step,
            action: CheckAction::Merge {
                method,
                source,
                target: tip(target),
            },
        };
        tips.insert(target, MergeInput::ResultOf(checks.len()));
        checks.push(check);
    }
    checks
}
