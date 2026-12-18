//! Integrate (§5.6): merge a base branch into its parent base branch, tag
//! it if asked, update the parent's auto-update base branches and land back
//! on the base branch. It never deletes a branch.

use crate::git_flow::admission::{
    behind_its_copy, checked_out_elsewhere, diverged_from_its_copy, fast_forward_steps,
    is_strictly_behind, push_branch, tag_blocker, worktree_blockers,
};
use crate::git_flow::config::{BaseBranch, FlowConfig, MergeStrategy};
use crate::git_flow::facts::{FactsRequest, FlowFacts, LocalBranch};
use crate::git_flow::messages::{default_merge_message, default_update_message};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowPlan, FlowStep, PlanResult, UpdateSource,
    branch_refspecs, fetch_allowed, read_tips,
};
use crate::services::{GitHooks, MergeFastForward, TagSigning};

const INTEGRATE: &str = "integrate";

/// What the Integrate dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntegrateOptions {
    /// The base branch merged into its parent.
    pub branch: String,
    /// An annotated tag on the parent; `None` makes no tag.
    pub tag: Option<String>,
    pub push: bool,
    /// Fast-forward the parent or an updated branch strictly behind its
    /// remote copy first.
    pub fast_forward_stale: bool,
}

impl IntegrateOptions {
    /// No tag and no push unless asked.
    pub fn new(branch: impl Into<String>) -> Self {
        Self {
            branch: branch.into(),
            tag: None,
            push: false,
            fast_forward_stale: true,
        }
    }

    pub fn facts_request(&self) -> FactsRequest {
        FactsRequest::for_branch(&self.branch)
    }
}

/// The base branch `branch` integrates into; `None` for a branch that is no
/// base branch, has no parent, or never merges upstream.
pub fn integrate_parent<'a>(config: &'a FlowConfig, branch: &str) -> Option<&'a BaseBranch> {
    let base = config.bases.iter().find(|base| base.name == branch)?;
    if base.upstream_strategy == MergeStrategy::None {
        return None;
    }
    let parent = base.parent.as_deref().filter(|parent| *parent != branch)?;
    config.bases.iter().find(|base| base.name == parent)
}

/// The parent's base branches that take its updates, as a finish's step 5
/// updates them. The integrated branch is one of them when it auto-updates,
/// as in git-flow-next, so classic `develop` takes back `main`'s merge.
pub fn integrate_updates<'a>(
    config: &'a FlowConfig,
    parent: &'a str,
) -> impl Iterator<Item = &'a str> + 'a {
    config
        .bases
        .iter()
        .filter(move |base| base.auto_update && base.parent.as_deref() == Some(parent))
        .map(|base| base.name.as_str())
}

/// Integrate's one fetch: the branch, its parent and the branches it
/// updates, each when the Git Flow remote has it. `remote_branches` lists
/// the remote's branches, `None` when there is no such remote. `None` when
/// `gitflow.<branch>.integrate.fetch` is false or nothing is left to fetch.
pub fn integrate_fetch(
    config: &FlowConfig,
    branch: &str,
    remote_branches: Option<&[&str]>,
) -> Option<FlowFetch> {
    let published = remote_branches?;
    let parent = integrate_parent(config, branch)?;
    if !fetch_allowed(config, branch, INTEGRATE) {
        return None;
    }
    let branches = [branch, parent.name.as_str()]
        .into_iter()
        .chain(integrate_updates(config, &parent.name));
    FlowFetch::of(config, branch_refspecs(config, branches, published))
}

/// What the plan reads about the branches it touches.
struct Subject<'a> {
    branch: &'a LocalBranch,
    parent: &'a LocalBranch,
    updates: Vec<&'a LocalBranch>,
}

fn subject<'a>(
    config: &FlowConfig,
    facts: &'a FlowFacts,
    options: &IntegrateOptions,
) -> Result<Subject<'a>, Vec<FlowBlocker>> {
    let Some(parent) = integrate_parent(config, &options.branch) else {
        return Err(vec![FlowBlocker::NoParent {
            branch: options.branch.clone(),
        }]);
    };
    let mut missing = Vec::new();
    let mut find = |name: &str| {
        let found = facts.branch(name);
        if found.is_none() {
            missing.push(FlowBlocker::MissingBranch {
                branch: name.to_owned(),
            });
        }
        found
    };
    let branch = find(&options.branch);
    let parent_branch = find(&parent.name);
    let updates: Vec<&LocalBranch> = integrate_updates(config, &parent.name)
        .filter_map(&mut find)
        .collect();
    match (branch, parent_branch) {
        (Some(branch), Some(parent)) if missing.is_empty() => Ok(Subject {
            branch,
            parent,
            updates,
        }),
        _ => Err(missing),
    }
}

impl<'a> Subject<'a> {
    /// The parent, then the updated branches.
    fn merged_into(&self) -> impl Iterator<Item = &'a LocalBranch> + Clone + '_ {
        std::iter::once(self.parent).chain(self.updates.iter().copied())
    }

    /// The branches merged into that are not the integrated branch, which is
    /// checked against its copy on its own and is never fast-forwarded.
    fn others(&self) -> impl Iterator<Item = &'a LocalBranch> + Clone + '_ {
        self.merged_into()
            .filter(|local| local.name != self.branch.name)
    }
}

/// The parent and the updated branches strictly behind their remote copies:
/// what "Fast-forward first" moves, whether or not it is ticked. Empty when
/// the branch can't be integrated.
pub fn stale_integrate_branches(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &IntegrateOptions,
) -> Vec<String> {
    let Ok(subject) = subject(config, facts, options) else {
        return Vec::new();
    };
    subject
        .others()
        .filter(|local| is_strictly_behind(local))
        .map(|local| local.name.clone())
        .collect()
}

/// §5.6's plan, with finish's admission checks as blockers.
pub fn integrate_plan(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &IntegrateOptions,
) -> PlanResult {
    let subject = subject(config, facts, options)?;
    let Subject {
        branch,
        parent,
        updates,
    } = &subject;
    let (branch, parent) = (*branch, *parent);
    let merged_into = subject.merged_into();
    let stale: Vec<&LocalBranch> = subject
        .others()
        .filter(|local| options.fast_forward_stale && is_strictly_behind(local))
        .collect();
    let parent_moves = stale.iter().any(|local| local.name == parent.name);
    let tag = options.tag.as_deref().filter(|tag| !tag.is_empty());

    let mut blockers = worktree_blockers(facts);
    blockers.extend(checked_out_elsewhere(
        facts,
        std::iter::once(branch).chain(subject.others()),
    ));
    blockers.extend(behind_its_copy(branch));
    blockers.extend(subject.others().filter_map(diverged_from_its_copy));
    let nothing_to_merge = !parent_moves
        && facts
            .topic_divergence(&parent.name)
            .is_some_and(|divergence| divergence.ahead == 0);
    if let Some(tag) = tag {
        blockers.extend(tag_blocker(facts, tag, parent, nothing_to_merge));
    }
    if !blockers.is_empty() {
        return Err(blockers);
    }

    let mut steps = fast_forward_steps(&stale);
    steps.push(FlowStep::Merge {
        branch: branch.name.clone(),
        into: parent.name.clone(),
        fast_forward: MergeFastForward::Never,
        message: default_merge_message(&branch.name, &parent.name),
        hooks: GitHooks::Run,
    });
    if let Some(tag) = tag {
        steps.push(FlowStep::Tag {
            tag: tag.to_owned(),
            on: parent.name.clone(),
            message: tag.to_owned(),
            signing: TagSigning::FromConfig,
        });
    }
    let source = match tag {
        Some(tag) => UpdateSource::Tag(tag.to_owned()),
        None => UpdateSource::Branch(parent.name.clone()),
    };
    for update in updates {
        steps.push(FlowStep::Update {
            branch: update.name.clone(),
            message: default_update_message(&source, &update.name),
            source: source.clone(),
            hooks: GitHooks::Run,
        });
    }
    steps.push(FlowStep::Checkout {
        branch: branch.name.clone(),
    });
    if options.push && facts.remote_branches.is_some() {
        steps.push(FlowStep::Push {
            remote: config.remote.clone(),
            branches: merged_into
                .clone()
                .map(|local| push_branch(facts, local, options.fast_forward_stale))
                .collect(),
            tag: tag.map(str::to_owned),
            delete: None,
        });
    }
    Ok(FlowPlan {
        command: FlowCommand::Integrate {
            branch: branch.name.clone(),
            into: parent.name.clone(),
        },
        steps,
        reads: read_tips(std::iter::once(branch).chain(merged_into)),
    })
}

#[cfg(test)]
mod tests;
