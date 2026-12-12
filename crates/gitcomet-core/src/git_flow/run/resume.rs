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
use crate::git_flow::inputs::GitFlowInputs;
use crate::git_flow::messages::default_squash_message;
use crate::git_flow::plan::FlowBlocker;
use crate::git_flow::record::{FlowOperationRecord, NextMergeState};
use crate::git_flow::run::{
    COMMAND, FlowOutcome, FlowRefusal, Run, current_config, original_positions, refused,
};
use crate::services::{
    CancellationToken, CommandOutput, GitHooks, GitRepository, Result, SequencerState, TagSigning,
};

/// The merge in progress, as Git names it.
const MERGE_HEAD: &str = "MERGE_HEAD";

pub(super) enum Foreign {
    GitFlowNext(Box<NextMergeState>),
    /// AVH names the target; the branch is the topic branch being merged.
    Avh {
        target: String,
    },
}

pub(super) fn resume(
    repo: &dyn GitRepository,
    inputs: &GitFlowInputs,
    foreign: Foreign,
    cancellation: &CancellationToken,
) -> Result<FlowOutcome> {
    let config = current_config(inputs)?;
    let branch = match &foreign {
        Foreign::GitFlowNext(state) => state.full_branch_name.clone(),
        Foreign::Avh { target } => avh_branch(repo, &config, target, cancellation)?,
    };
    let type_id = match &foreign {
        Foreign::GitFlowNext(state) => state.branch_type.clone(),
        Foreign::Avh { target } => match classify(&branch, &config) {
            FlowRole::Topic { topic, .. } => topic.id.clone(),
            _ => {
                return Err(refused(FlowRefusal::PausedBranchUnknown {
                    target: target.clone(),
                }));
            }
        },
    };
    let Some(topic) = config.topics.iter().find(|topic| topic.id == type_id) else {
        return Err(refused(FlowRefusal::Blocked(vec![
            FlowBlocker::UnknownType { type_id },
        ])));
    };

    let finished = finish_in_progress(repo, &foreign, &branch, cancellation)?;
    let request = FactsRequest {
        topic: Some(branch.clone()),
        ..FactsRequest::default()
    };
    let facts = gather(repo, &config, &request, cancellation)?;
    let mut options = FinishOptions::defaults(&config, topic, &branch, &facts, None);
    if let Foreign::GitFlowNext(state) = &foreign {
        take_next_options(&mut options, state);
    }
    let plan = resume_finish_plan(&config, &facts, &options)
        .map_err(|blockers| refused(FlowRefusal::Blocked(blockers)))?;
    let positions = original_positions(&plan, &facts);
    let hook = HookContext::of(&config, &plan);
    let mut run = Run::new(
        repo,
        FlowOperationRecord::new(plan, positions),
        cancellation,
        hook,
    );
    run.outputs = finished;
    run.save()?;
    repo.clear_foreign_git_flow_state()?;
    run.run_remaining()
}

/// Commits the merge the other tool left in progress, continues its rebase,
/// or commits git-flow-next's staged squash.
fn finish_in_progress(
    repo: &dyn GitRepository,
    foreign: &Foreign,
    branch: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<CommandOutput>> {
    let hooks = match foreign {
        Foreign::GitFlowNext(state) => GitHooks::from_skip(state.no_verify),
        Foreign::Avh { .. } => GitHooks::Run,
    };
    if repo.sequencer_state(cancellation)? == SequencerState::RebaseOrApply {
        return Ok(vec![repo.rebase_continue_with_output()?]);
    }
    let message = match (repo.merge_commit_message(cancellation)?, foreign) {
        (Some(message), _) => message,
        (None, Foreign::GitFlowNext(state))
            if state.merge_strategy == MergeStrategy::Squash.as_str()
                && !repo.status(cancellation)?.staged.is_empty() =>
        {
            state
                .squash_message
                .clone()
                .unwrap_or_else(|| default_squash_message(branch, &state.parent_branch))
        }
        _ => return Ok(Vec::new()),
    };
    repo.commit_with_hooks(&message, None, hooks)?;
    Ok(vec![CommandOutput {
        stdout: format!("Commit: {message}"),
        ..CommandOutput::empty_success(COMMAND)
    }])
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
    cancellation: &CancellationToken,
) -> Result<CommandOutput> {
    let mut outputs = Vec::new();
    if repo.sequencer_state(cancellation)? == SequencerState::RebaseOrApply {
        outputs.push(repo.rebase_abort_with_output()?);
    } else if repo.merge_commit_message(cancellation)?.is_some() {
        outputs.push(repo.merge_abort_with_output()?);
    }
    repo.clear_foreign_git_flow_state()?;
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
