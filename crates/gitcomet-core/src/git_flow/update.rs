//! Update from parent (§5.5): bring the parent's new commits into a topic
//! branch by merge or rebase, built from the settings and the facts alone.

use crate::git_flow::admission::{
    behind_its_copy, checked_out_elsewhere, fast_forward_steps, is_strictly_behind, topic_branch,
    worktree_blockers,
};
use crate::git_flow::config::{DOWNSTREAM_STRATEGY, FlowConfig, MergeStrategy, TopicType};
use crate::git_flow::facts::{FactsRequest, FlowFacts};
use crate::git_flow::finish::finish_target;
use crate::git_flow::messages::default_merge_message;
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowPlan, FlowStep, PlanResult, fetch_allowed,
    published_refspecs, read_tips,
};
use crate::services::{GitHooks, MergeFastForward};

const UPDATE: &str = "update";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum UpdateMethod {
    /// Merges the parent, fast-forwarding when the branch has no own commits.
    Merge,
    Rebase,
}

/// What the Update dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateOptions {
    pub type_id: String,
    /// The full branch name, prefix included.
    pub branch: String,
    pub method: UpdateMethod,
    /// Fast-forward a parent strictly behind its remote copy first.
    pub fast_forward_stale: bool,
}

impl UpdateOptions {
    /// §5.5's defaults for updating `branch`.
    pub fn defaults(config: &FlowConfig, topic: &TopicType, branch: &str) -> Self {
        Self {
            type_id: topic.id.clone(),
            branch: branch.to_owned(),
            method: default_update_method(config, topic),
            fast_forward_stale: true,
        }
    }

    pub fn facts_request(&self) -> FactsRequest {
        FactsRequest::for_branch(&self.branch)
    }
}

/// `gitflow.<type>.update.downstreamStrategy`, then the type's
/// `downstreamStrategy`, then merge.
pub fn default_update_method(config: &FlowConfig, topic: &TopicType) -> UpdateMethod {
    let configured = config
        .string_option(&topic.id, UPDATE, DOWNSTREAM_STRATEGY)
        .and_then(MergeStrategy::from_config);
    match configured.unwrap_or(topic.downstream_strategy) {
        MergeStrategy::Rebase => UpdateMethod::Rebase,
        MergeStrategy::None | MergeStrategy::Merge | MergeStrategy::Squash => UpdateMethod::Merge,
    }
}

/// Update's one fetch: the branch and its parent, each when the Git Flow
/// remote has it. `remote_branches` lists the remote's branches, `None` when
/// there is no such remote. `None` when `gitflow.<type>.update.fetch` is
/// false or nothing is left to fetch.
pub fn update_fetch(
    config: &FlowConfig,
    topic: &TopicType,
    branch: &str,
    parent: &str,
    remote_branches: Option<&[&str]>,
) -> Option<FlowFetch> {
    let published = remote_branches?;
    if !fetch_allowed(config, &topic.id, UPDATE) {
        return None;
    }
    FlowFetch::of(
        config,
        published_refspecs(config, [branch, parent], published),
    )
}

/// A rebase rewrites a branch the remote has, so the next push must force.
pub fn rewrites_published(facts: &FlowFacts, options: &UpdateOptions) -> bool {
    options.method == UpdateMethod::Rebase && facts.remote_branch(&options.branch).is_some()
}

/// The parent, when "Fast-forward first" would move it.
pub fn stale_update_parent(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &UpdateOptions,
) -> Option<String> {
    let (topic, branch) = topic_branch(config, facts, &options.type_id, &options.branch).ok()?;
    let parent = facts.branch(&finish_target(topic, &branch.name, facts))?;
    is_strictly_behind(parent).then(|| parent.name.clone())
}

/// §5.5's plan, with what stops a fresh update as blockers: fast-forward a
/// stale parent if asked, then merge it into the branch or rebase onto it.
/// The parent is where the branch finishes.
pub fn update_plan(config: &FlowConfig, facts: &FlowFacts, options: &UpdateOptions) -> PlanResult {
    let (topic, branch) = topic_branch(config, facts, &options.type_id, &options.branch)?;
    let parent_name = finish_target(topic, &branch.name, facts);
    let Some(parent) = facts.branch(&parent_name) else {
        return Err(vec![FlowBlocker::MissingBranch {
            branch: parent_name,
        }]);
    };
    let parent_moves = options.fast_forward_stale && is_strictly_behind(parent);
    let mut blockers = worktree_blockers(facts);
    blockers.extend(checked_out_elsewhere(facts, [branch]));
    blockers.extend(behind_its_copy(branch));
    let up_to_date = facts
        .topic_divergence(&parent.name)
        .is_some_and(|divergence| divergence.behind == 0);
    if up_to_date && !parent_moves {
        blockers.push(FlowBlocker::UpToDate {
            branch: branch.name.clone(),
            parent: parent.name.clone(),
        });
    }
    if !blockers.is_empty() {
        return Err(blockers);
    }

    let mut steps = if parent_moves {
        fast_forward_steps(&[parent])
    } else {
        Vec::new()
    };
    steps.push(match options.method {
        UpdateMethod::Merge => FlowStep::Merge {
            branch: parent.name.clone(),
            into: branch.name.clone(),
            fast_forward: MergeFastForward::Allow,
            message: default_merge_message(&parent.name, &branch.name),
            hooks: GitHooks::Run,
        },
        UpdateMethod::Rebase => FlowStep::Rebase {
            branch: branch.name.clone(),
            onto: parent.name.clone(),
            from: branch.tip.clone(),
        },
    });
    Ok(FlowPlan {
        command: FlowCommand::Update {
            type_id: topic.id.clone(),
            branch: branch.name.clone(),
        },
        steps,
        reads: read_tips([branch, parent]),
    })
}

#[cfg(test)]
mod tests;
