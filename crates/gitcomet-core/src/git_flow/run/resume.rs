//! Continuing a finish git-flow-next or git-flow AVH paused, in resume mode:
//! the options come from their state, admission and the drift check are
//! skipped, the remote branch is never deleted, and the done checks skip
//! what the other tool already did. Their state file goes once GitComet's
//! record takes over.

use crate::domain::CommitId;
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, MergeStrategy};
use crate::git_flow::facts::{FactsRequest, FlowFacts, gather};
use crate::git_flow::finish::{FinishOptions, FinishTag, MergeMethod, resume_finish_plan};
use crate::git_flow::hooks::HookContext;
use crate::git_flow::inputs::{ForeignStateFile, GitFlowInputs};
use crate::git_flow::plan::{FlowPlan, FlowStep, UpdateSource};
use crate::git_flow::record::{FlowOperationRecord, NextMergeState, PendingGit};
use crate::git_flow::run::{
    COMMAND, FlowOutcome, FlowRefusal, Run, current_config, original_positions, refused,
};
use crate::services::{
    CancellationToken, CommandOutput, GitHooks, GitRepository, Result, TagSigning,
};
use crate::submodule_push::SubmodulePushGuard;

/// The merge in progress, as Git names it.
const MERGE_HEAD: &str = "MERGE_HEAD";

pub(super) enum Foreign {
    GitFlowNext(Box<NextMergeState>),
    /// AVH names the target; the branch is the topic branch being merged.
    Avh {
        target: String,
    },
}

impl Foreign {
    fn file(&self) -> ForeignStateFile {
        match self {
            Self::GitFlowNext(_) => ForeignStateFile::NextMerge,
            Self::Avh { .. } => ForeignStateFile::AvhMergeBase,
        }
    }

    fn parent(&self) -> &str {
        match self {
            Self::GitFlowNext(state) => &state.parent_branch,
            Self::Avh { target } => target,
        }
    }
}

pub(super) fn resume(
    repo: &dyn GitRepository,
    inputs: &GitFlowInputs,
    foreign: Foreign,
    submodule_guard: SubmodulePushGuard,
    cancellation: &CancellationToken,
) -> Result<FlowOutcome> {
    let mut run = prepare(repo, inputs, &foreign, cancellation)?;
    run.submodule_guard = submodule_guard;
    for step in &run.record.plan.steps[run.record.next_step..] {
        if let FlowStep::Tag { tag, .. } = step
            && let Some(invalid) = crate::git_flow::admission::tag_name_blocker(tag)
        {
            return Err(super::blocked(invalid));
        }
    }
    run.save()?;
    repo.clear_foreign_git_flow_state(&[foreign.file()])?;
    run.resolve_pause()?;
    run.run_remaining()
}

fn prepare<'a>(
    repo: &'a dyn GitRepository,
    inputs: &GitFlowInputs,
    foreign: &Foreign,
    cancellation: &'a CancellationToken,
) -> Result<Run<'a>> {
    let config = current_config(inputs)?;
    let parent = foreign.parent();
    let branch = match foreign {
        Foreign::GitFlowNext(state) => state.full_branch_name.clone(),
        Foreign::Avh { target } => avh_branch(repo, &config, target, cancellation)?,
    };
    let FlowRole::Topic { topic, .. } = classify(&branch, &config) else {
        return Err(refused(FlowRefusal::PausedBranchUnknown {
            target: parent.to_owned(),
        }));
    };
    if branch == parent || parent.is_empty() {
        return Err(refused(FlowRefusal::OperationChanged));
    }
    let request = FactsRequest {
        topic: Some(branch.clone()),
        ..FactsRequest::default()
    };
    let facts = gather(repo, &config, &request, cancellation)?;
    let mut options = FinishOptions::defaults(&config, topic, &branch, &facts, None);
    options.rebase_first = false;
    options.method = MergeMethod::MergeCommit;
    options.update.clear();
    options.update_from_branch = false;
    if let Foreign::GitFlowNext(state) = foreign {
        validate_progress(state, &topic.id)?;
        take_next_options(&mut options, state);
    }
    let mut plan = resume_finish_plan(&config, &facts, &options, parent)
        .map_err(|blockers| refused(FlowRefusal::Blocked(blockers)))?;
    if let Foreign::GitFlowNext(state) = foreign {
        apply_progress(&mut plan, state, &facts)?;
    }
    let positions = original_positions(&plan, &facts);
    let hook = HookContext::of(&config, &plan);
    let mut run = Run::new(
        repo,
        FlowOperationRecord::new(plan, positions),
        cancellation,
        hook,
    );
    position_run(&mut run, foreign)?;
    Ok(run)
}

fn validate_progress(state: &NextMergeState, type_id: &str) -> Result<()> {
    let children = &state.child_branches;
    if state.branch_type != type_id
        || !matches!(
            state.current_step.as_str(),
            "merge" | "create_tag" | "update_children" | "delete_branch"
        )
        || !matches!(state.merge_strategy.as_str(), "merge" | "squash" | "rebase")
        || children.contains(&state.full_branch_name)
        || children.contains(&state.parent_branch)
        || state
            .updated_branches
            .iter()
            .any(|name| !children.contains(name))
        || (!state.current_child_branch.is_empty()
            && (state.current_step != "update_children"
                || !children.contains(&state.current_child_branch)
                || state.updated_branches.contains(&state.current_child_branch)))
    {
        return Err(refused(FlowRefusal::OperationChanged));
    }
    Ok(())
}

fn apply_progress(plan: &mut FlowPlan, state: &NextMergeState, facts: &FlowFacts) -> Result<()> {
    plan.steps.retain(|step| {
        !matches!(step, FlowStep::Update { branch, .. }
        if state.current_step == "delete_branch" || state.updated_branches.contains(branch))
    });
    for step in &mut plan.steps {
        let FlowStep::Update {
            branch,
            source,
            message,
            hooks,
        } = step
        else {
            continue;
        };
        let parent = &state.parent_branch;
        *source = UpdateSource::Branch(parent.clone());
        match state.child_strategies.get(branch).map(String::as_str) {
            None | Some("" | "merge") => {}
            Some("rebase") => {
                let from = facts
                    .branch(branch)
                    .ok_or_else(|| refused(FlowRefusal::OperationChanged))?;
                *step = FlowStep::Rebase {
                    branch: branch.clone(),
                    onto: parent.clone(),
                    from: from.tip.clone(),
                };
            }
            Some("squash") => {
                *step = FlowStep::Squash {
                    branch: parent.clone(),
                    into: branch.clone(),
                    message: Some(message.clone()),
                    hooks: *hooks,
                };
            }
            _ => return Err(refused(FlowRefusal::OperationChanged)),
        }
    }
    Ok(())
}

fn position_run(run: &mut Run<'_>, foreign: &Foreign) -> Result<()> {
    let mut current_child = "";
    if let Foreign::GitFlowNext(state) = foreign
        && state.current_step != "merge"
    {
        while let Some(step) = run.record.plan.steps.get(run.record.next_step) {
            match step {
                FlowStep::Rebase { branch, .. } if branch == &state.full_branch_name => {}
                FlowStep::Squash { into, .. } if into == &state.parent_branch => {}
                FlowStep::Merge { .. } if run.is_done(step)? => {}
                FlowStep::Merge { .. } => return Err(refused(FlowRefusal::OperationChanged)),
                FlowStep::Tag { tag, .. } if state.current_step != "create_tag" => {
                    if !run.is_done(step)? {
                        return Err(refused(FlowRefusal::OperationChanged));
                    }
                    run.record.tag_object = run.repo.git_flow_tag_object(tag)?;
                }
                _ => break,
            }
            run.record.next_step += 1;
        }
        current_child = &state.current_child_branch;
    }
    let Some(step) = run.record.plan.steps.get(run.record.next_step).cloned() else {
        return Err(refused(FlowRefusal::OperationChanged));
    };
    if !current_child.is_empty() && step.moved_branch() != Some(current_child) {
        return Err(refused(FlowRefusal::OperationChanged));
    }
    let pending = run.repo.git_flow_pending(run.cancellation)?;
    if pending == PendingGit::Idle {
        return Ok(());
    }
    if let FlowStep::Squash { branch, into, .. } = &step {
        if !run.squash_source_matches(branch)? {
            return Err(refused(FlowRefusal::OperationChanged));
        }
        run.record.squash_base = run.expected_tip(into).cloned();
    }
    run.record.pause = run.pause_for(&step)?;
    if run.record.pause.is_none() {
        return Err(refused(FlowRefusal::OperationChanged));
    }
    Ok(())
}

/// git-flow-next's recorded choices over the settings' defaults.
fn take_next_options(options: &mut FinishOptions, state: &NextMergeState) {
    if state.merge_strategy == MergeStrategy::Squash.as_str() {
        options.method = MergeMethod::Squash;
    } else if state.merge_strategy == MergeStrategy::Rebase.as_str() {
        options.rebase_first = true;
    }
    let name = state
        .tag_name
        .clone()
        .or_else(|| options.tag.as_ref().map(|tag| tag.name.clone()));
    options.tag = name.filter(|_| state.should_tag).map(|name| FinishTag {
        message: state.tag_message.clone().unwrap_or_else(|| name.clone()),
        signing: if state.should_sign {
            TagSigning::Sign {
                key: state.signing_key.clone(),
            }
        } else {
            TagSigning::FromConfig
        },
        name,
    });
    options.update = state.child_branches.clone();
    options.merge_message = state.merge_message.clone().or(options.merge_message.take());
    options.update_message = state
        .update_message
        .clone()
        .or(options.update_message.take());
    options.squash_message = state.squash_message.clone();
    options.hooks = GitHooks::from_skip(state.no_verify);
}

/// The topic branch AVH was merging into `target`: the merge in progress, or
/// else a merge parent of the target's tip.
fn avh_branch(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    target: &str,
    cancellation: &CancellationToken,
) -> Result<String> {
    let facts = gather(repo, config, &FactsRequest::default(), cancellation)?;
    let merging = repo
        .merge_commit_message(cancellation)?
        .map(|_| repo.resolve_commit(&CommitId(MERGE_HEAD.into())))
        .transpose()?;
    let candidates: Vec<CommitId> = match merging {
        Some(commit) => vec![commit.id],
        None => match facts.branch(target) {
            Some(local) => repo
                .resolve_commit(&local.tip)?
                .parent_ids
                .into_iter()
                .skip(1)
                .collect(),
            None => Vec::new(),
        },
    };
    let mut found = topic_branches_at(config, &facts, &candidates);
    match (found.pop(), found.is_empty()) {
        (Some(branch), true) => Ok(branch),
        _ => Err(refused(FlowRefusal::PausedBranchUnknown {
            target: target.to_owned(),
        })),
    }
}

fn topic_branches_at(config: &FlowConfig, facts: &FlowFacts, commits: &[CommitId]) -> Vec<String> {
    facts
        .branches
        .iter()
        .filter(|branch| commits.contains(&branch.tip))
        .filter(|branch| matches!(classify(&branch.name, config), FlowRole::Topic { .. }))
        .map(|branch| branch.name.clone())
        .collect()
}

/// Gives up another tool's paused finish, which keeps no record of what it
/// moved: aborts the merge or rebase it left in progress and removes its
/// state file, so Git Flow commands run again.
pub(super) fn abandon(
    repo: &dyn GitRepository,
    inputs: &GitFlowInputs,
    foreign: Foreign,
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let mut outputs = Vec::new();
    if repo.git_flow_pending(cancellation)? != PendingGit::Idle {
        let mut run = prepare(repo, inputs, &foreign, cancellation)?;
        run.abort_git_operation()?;
        outputs = run.outputs;
    }
    repo.clear_foreign_git_flow_state(&[foreign.file()])?;
    Ok(CommandOutput::combine(COMMAND, &outputs))
}

#[cfg(test)]
mod tests {
    use crate::git_flow::finish::{FinishOptions, FinishTag, MergeMethod};
    use crate::git_flow::record::NextMergeState;
    use crate::git_flow::run::resume::take_next_options;
    use crate::services::{GitHooks, TagSigning};

    fn options(tag: Option<&str>) -> FinishOptions {
        FinishOptions {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
            method: MergeMethod::MergeCommitUnlessSingle,
            rebase_first: false,
            tag: tag.map(|name| FinishTag {
                name: name.to_owned(),
                message: name.to_owned(),
                signing: TagSigning::FromConfig,
            }),
            update: Vec::new(),
            update_from_branch: false,
            delete_branch: true,
            remove_worktree: false,
            delete_remote: false,
            push: false,
            fast_forward_stale: true,
            merge_message: None,
            update_message: None,
            squash_message: None,
            hooks: GitHooks::Run,
        }
    }

    #[test]
    fn test_a_tag_needs_a_name_from_the_state_or_the_settings() {
        let state = NextMergeState {
            should_tag: true,
            should_sign: true,
            merge_strategy: "squash".to_owned(),
            no_verify: true,
            ..NextMergeState::default()
        };
        let mut unnamed = options(None);
        take_next_options(&mut unnamed, &state);
        assert_eq!(unnamed.tag, None);
        assert_eq!(
            (unnamed.method, unnamed.hooks),
            (MergeMethod::Squash, GitHooks::Skip)
        );

        let mut named = options(Some("v1.4"));
        take_next_options(&mut named, &state);
        assert_eq!(
            named.tag,
            Some(FinishTag {
                name: "v1.4".to_owned(),
                message: "v1.4".to_owned(),
                signing: TagSigning::Sign { key: None },
            })
        );

        let untagged = NextMergeState {
            should_tag: false,
            tag_name: Some("v1.4".to_owned()),
            ..state
        };
        take_next_options(&mut named, &untagged);
        assert_eq!(named.tag, None);
    }
}
