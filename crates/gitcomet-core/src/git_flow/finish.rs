//! Finish (§5.4): its options and their defaults, its target, and its plan,
//! built from the settings and the facts alone.

use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, MergeStrategy, TopicType};
use crate::git_flow::facts::{FactsRequest, FlowFacts, LocalBranch};
use crate::git_flow::messages::{
    default_merge_message, default_squash_message, default_update_message, expand_template,
};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowPlan, FlowStep, PlanResult, PushBranch, RemoteDelete,
    UpdateSource,
};
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use serde::{Deserialize, Serialize};

const FINISH: &str = "finish";

/// How step 3 brings the branch into its target.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    /// `merge --no-ff`.
    MergeCommit,
    /// `--ff` when the branch has exactly one commit the target lacks, else
    /// `--no-ff`: AVH's feature rule.
    MergeCommitUnlessSingle,
    FastForward,
    /// Refused in the checks when the target cannot fast-forward.
    FastForwardOnly,
    Squash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FinishTag {
    pub name: String,
    pub message: String,
    pub signing: TagSigning,
}

/// What the Finish dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FinishOptions {
    pub type_id: String,
    /// The full branch name, prefix included.
    pub branch: String,
    pub method: MergeMethod,
    pub rebase_first: bool,
    /// `None` makes no tag.
    pub tag: Option<FinishTag>,
    /// The branches of steps 5 and 6 to merge into; the others are skipped.
    pub update: Vec<String>,
    /// `nobackmerge`: steps 5 and 6 merge the branch itself, not the tag or
    /// the target.
    pub update_from_branch: bool,
    pub delete_branch: bool,
    pub delete_remote: bool,
    pub push: bool,
    /// Fast-forward a target or step 5–6 branch strictly behind its remote
    /// copy first.
    pub fast_forward_stale: bool,
    /// A `%b`/`%p` template for step 3's merge message; `None` is the default.
    pub merge_message: Option<String>,
    /// A `%b`/`%p` template for the messages of steps 5 and 6.
    pub update_message: Option<String>,
    pub squash_message: Option<String>,
    pub hooks: GitHooks,
}

impl FinishOptions {
    /// §5.4's defaults for finishing `branch`. `remembered` is this
    /// repository's last choice to delete the remote branch for the type.
    pub fn defaults(
        config: &FlowConfig,
        topic: &TopicType,
        branch: &str,
        facts: &FlowFacts,
        remembered: Option<bool>,
    ) -> Self {
        let flag = |option| config.bool_option(&topic.id, FINISH, option) == Some(true);
        let text = |option| {
            config
                .string_option(&topic.id, FINISH, option)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let tag = (topic.tag && !flag("notag")).then(|| {
            let name = format!("{}{}", topic.tag_prefix, short_name(config, topic, branch));
            FinishTag {
                message: text("message").unwrap_or_else(|| name.clone()),
                signing: if flag("sign") {
                    TagSigning::Sign {
                        key: text("signingkey"),
                    }
                } else {
                    TagSigning::FromConfig
                },
                name,
            }
        });
        let target = finish_target(topic, branch, facts);
        let candidates = update_candidates(config, topic, &target, facts);
        let mut update = if flag("nodevelopmerge") {
            Vec::new()
        } else {
            candidates.bases
        };
        update.extend(candidates.open);
        Self {
            type_id: topic.id.clone(),
            branch: branch.to_owned(),
            method: default_merge_method(config, topic),
            rebase_first: default_rebase_first(config, topic),
            tag,
            update,
            update_from_branch: flag("nobackmerge"),
            delete_branch: !(flag("keep") || flag("keeplocal")),
            delete_remote: facts.remote_branch(branch).is_some() && remembered == Some(true),
            push: facts.remote_branches.is_some() && flag("push"),
            fast_forward_stale: true,
            merge_message: text("mergemessage"),
            update_message: text("updatemessage"),
            squash_message: None,
            hooks: GitHooks::from_skip(flag("noverify")),
        }
    }

    pub fn facts_request(&self) -> FactsRequest {
        finish_facts_request(&self.branch)
    }
}

/// What finishing `branch` plans from, asked before its options exist.
pub fn finish_facts_request(branch: &str) -> FactsRequest {
    FactsRequest {
        revisions: Vec::new(),
        topic: Some(branch.to_owned()),
        working_tree: true,
    }
}

/// The name after the type's prefix.
fn short_name<'a>(config: &'a FlowConfig, topic: &TopicType, branch: &'a str) -> &'a str {
    match classify(branch, config) {
        FlowRole::Topic {
            topic: found,
            short_name,
        } if found.id == topic.id => short_name,
        _ => branch.strip_prefix(topic.prefix.as_str()).unwrap_or(branch),
    }
}

/// The first of §5.4's merge method rules that matches.
pub fn default_merge_method(config: &FlowConfig, topic: &TopicType) -> MergeMethod {
    let flag = |option| config.bool_option(&topic.id, FINISH, option) == Some(true);
    let merge = config.string_option(&topic.id, FINISH, "merge");
    if flag("squash")
        || merge == Some(MergeStrategy::Squash.as_str())
        || topic.upstream_strategy == MergeStrategy::Squash
    {
        MergeMethod::Squash
    } else if flag("ff-only") {
        MergeMethod::FastForwardOnly
    } else if flag("no-ff") {
        MergeMethod::MergeCommit
    } else if flag("ff") {
        MergeMethod::FastForward
    } else if topic.tag {
        MergeMethod::MergeCommit
    } else {
        MergeMethod::MergeCommitUnlessSingle
    }
}

pub fn default_rebase_first(config: &FlowConfig, topic: &TopicType) -> bool {
    config.bool_option(&topic.id, FINISH, "rebase") == Some(true)
        || config.string_option(&topic.id, FINISH, "merge") == Some(MergeStrategy::Rebase.as_str())
        || topic.upstream_strategy == MergeStrategy::Rebase
}

/// AVH's target rule: the type's parent, unless the type starts from its own
/// parent and the branch's recorded base is an existing local branch.
pub fn finish_target(topic: &TopicType, branch: &str, facts: &FlowFacts) -> String {
    let base = facts
        .topic
        .as_ref()
        .filter(|facts| facts.branch == branch)
        .and_then(|facts| facts.base.as_deref())
        .filter(|base| facts.branch(base).is_some());
    match base {
        Some(base) if topic.start_point == topic.parent => base.to_owned(),
        _ => topic.parent.clone(),
    }
}

/// The branches steps 5 and 6 could merge into.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UpdateCandidates {
    /// Step 5: base branches under the target that take its updates.
    pub bases: Vec<String>,
    /// Step 6: open branches of tagged types that finish into the same
    /// target but start elsewhere, for a type that starts from its parent.
    pub open: Vec<String>,
}

/// Steps 5 and 6 run only when the target is the type's parent.
pub fn update_candidates(
    config: &FlowConfig,
    topic: &TopicType,
    target: &str,
    facts: &FlowFacts,
) -> UpdateCandidates {
    if target != topic.parent {
        return UpdateCandidates::default();
    }
    let bases = config
        .bases
        .iter()
        .filter(|base| base.auto_update && base.parent.as_deref() == Some(target))
        .map(|base| base.name.clone())
        .collect();
    let open_types: Vec<&TopicType> = step_six_types(config, topic).collect();
    let open = facts
        .branches
        .iter()
        .filter(|branch| {
            matches!(
                classify(&branch.name, config),
                FlowRole::Topic { topic: other, .. } if open_types.iter().any(|open| open.id == other.id)
            )
        })
        .map(|branch| branch.name.clone())
        .collect();
    UpdateCandidates { bases, open }
}

/// The types whose open branches step 6 merges into: for a tagged type that
/// starts from its parent, every other tagged type that finishes into the
/// same parent but starts elsewhere.
pub fn step_six_types<'a>(
    config: &'a FlowConfig,
    topic: &'a TopicType,
) -> impl Iterator<Item = &'a TopicType> {
    let applies = topic.tag && topic.start_point == topic.parent;
    config.topics.iter().filter(move |other| {
        applies
            && other.id != topic.id
            && other.tag
            && other.parent == topic.parent
            && other.start_point != topic.parent
    })
}

/// Finish's one fetch: the branch and every base branch the remote has, and
/// the branches of the types step 6 merges into. `remote_branches` lists the
/// Git Flow remote's branches, `None` when there is no such remote; a branch
/// the remote lacks would fail the whole fetch. `None` when
/// `gitflow.<type>.finish.fetch` is false, there is no remote or nothing to
/// fetch.
pub fn finish_fetch(
    config: &FlowConfig,
    topic: &TopicType,
    branch: &str,
    remote_branches: Option<&[&str]>,
) -> Option<FlowFetch> {
    let published = remote_branches?;
    if config.bool_option(&topic.id, FINISH, "fetch") == Some(false) {
        return None;
    }
    let remote = &config.remote;
    let mut refspecs: Vec<String> = std::iter::once(branch)
        .chain(config.bases.iter().map(|base| base.name.as_str()))
        .filter(|name| published.contains(name))
        .map(|name| format!("+refs/heads/{name}:refs/remotes/{remote}/{name}"))
        .collect();
    for other in step_six_types(config, topic).filter(|other| !other.prefix.is_empty()) {
        refspecs.push(format!(
            "+refs/heads/{0}*:refs/remotes/{remote}/{0}*",
            other.prefix
        ));
    }
    refspecs.dedup();
    (!refspecs.is_empty()).then(|| FlowFetch {
        remote: remote.clone(),
        refspecs,
    })
}

/// Whether a plan checks admission. Resume mode skips it, as Continue and
/// continuing another tool's finish do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Admission {
    Check,
    Skip,
}

/// §5.4's plan for a fresh finish, with the admission checks as blockers.
pub fn finish_plan(config: &FlowConfig, facts: &FlowFacts, options: &FinishOptions) -> PlanResult {
    plan(config, facts, options, Admission::Check)
}

/// The plan for continuing another tool's paused finish: no admission checks,
/// and nothing fast-forwarded.
pub fn resume_finish_plan(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
) -> PlanResult {
    let options = FinishOptions {
        fast_forward_stale: false,
        delete_remote: false,
        ..options.clone()
    };
    plan(config, facts, &options, Admission::Skip)
}

/// What the plan reads about the branches it touches.
struct Subject<'a> {
    topic: &'a TopicType,
    branch: &'a LocalBranch,
    target: &'a LocalBranch,
    /// Step 5's branches, then step 6's, as chosen.
    updates: Vec<&'a LocalBranch>,
    /// The last chosen step-5 branch, where the finish lands.
    landing: &'a str,
}

fn subject<'a>(
    config: &'a FlowConfig,
    facts: &'a FlowFacts,
    options: &FinishOptions,
) -> Result<Subject<'a>, Vec<FlowBlocker>> {
    let Some(topic) = config.topics.iter().find(|t| t.id == options.type_id) else {
        return Err(vec![FlowBlocker::UnknownType {
            type_id: options.type_id.clone(),
        }]);
    };
    if topic.upstream_strategy == MergeStrategy::None {
        return Err(vec![FlowBlocker::NotFinishable {
            type_id: topic.id.clone(),
        }]);
    }
    let Some(branch) = facts.branch(&options.branch) else {
        return Err(vec![FlowBlocker::MissingBranch {
            branch: options.branch.clone(),
        }]);
    };
    if !matches!(classify(&branch.name, config), FlowRole::Topic { topic: found, .. } if found.id == topic.id)
    {
        return Err(vec![FlowBlocker::WrongType {
            branch: branch.name.clone(),
            type_id: topic.id.clone(),
        }]);
    }
    let target_name = finish_target(topic, &branch.name, facts);
    let candidates = update_candidates(config, topic, &target_name, facts);
    let mut missing: Vec<FlowBlocker> = Vec::new();
    let mut find = |name: &str| {
        let found = facts.branch(name);
        if found.is_none() {
            missing.push(FlowBlocker::MissingBranch {
                branch: name.to_owned(),
            });
        }
        found
    };
    let target = find(&target_name);
    let chosen = |name: &&String| options.update.contains(name);
    let bases: Vec<&LocalBranch> = candidates
        .bases
        .iter()
        .filter(chosen)
        .filter_map(|name| find(name))
        .collect();
    let open: Vec<&LocalBranch> = candidates
        .open
        .iter()
        .filter(chosen)
        .filter_map(|name| find(name))
        .collect();
    let Some(target) = target.filter(|_| missing.is_empty()) else {
        return Err(missing);
    };
    let landing = bases
        .last()
        .map_or(target.name.as_str(), |base| base.name.as_str());
    Ok(Subject {
        topic,
        branch,
        target,
        landing,
        updates: bases.into_iter().chain(open).collect(),
    })
}

fn plan(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
    admission: Admission,
) -> PlanResult {
    let subject = subject(config, facts, options)?;
    let Subject {
        topic,
        branch,
        target,
        ..
    } = &subject;
    let against_target = facts.topic_divergence(&target.name);
    let stale: Vec<&LocalBranch> = std::iter::once(*target)
        .chain(subject.updates.iter().copied())
        .filter(|local| options.fast_forward_stale && is_strictly_behind(local))
        .collect();
    let target_moves = stale.iter().any(|local| local.name == target.name);
    if admission == Admission::Check {
        let blockers = admission_blockers(facts, options, &subject, target_moves);
        if !blockers.is_empty() {
            return Err(blockers);
        }
    }

    let mut steps: Vec<FlowStep> = stale
        .iter()
        .filter_map(|local| {
            let copy = local.remote.as_ref()?;
            Some(FlowStep::FastForward {
                branch: local.name.clone(),
                from: local.tip.clone(),
                to: copy.tip.clone(),
            })
        })
        .collect();
    let behind_target = against_target.map(|divergence| divergence.behind);
    if options.rebase_first && (target_moves || behind_target != Some(0)) {
        steps.push(FlowStep::Rebase {
            branch: branch.name.clone(),
            onto: target.name.clone(),
            from: branch.tip.clone(),
        });
    }
    steps.push(merge_step(
        options,
        branch,
        target,
        against_target.map(|d| d.ahead),
    ));
    let tag = options.tag.as_ref().filter(|_| topic.tag);
    if let Some(tag) = tag {
        steps.push(FlowStep::Tag {
            tag: tag.name.clone(),
            on: target.name.clone(),
            message: tag.message.clone(),
            signing: tag.signing.clone(),
        });
    }
    let source = match tag {
        _ if options.update_from_branch => UpdateSource::Branch(branch.name.clone()),
        Some(tag) => UpdateSource::Tag(tag.name.clone()),
        None => UpdateSource::Branch(target.name.clone()),
    };
    for update in &subject.updates {
        steps.push(FlowStep::Update {
            branch: update.name.clone(),
            message: match &options.update_message {
                Some(template) => expand_template(template, &update.name, &target.name),
                None => default_update_message(&source, &update.name),
            },
            source: source.clone(),
            hooks: options.hooks,
        });
    }
    steps.push(FlowStep::Checkout {
        branch: subject.landing.to_owned(),
    });
    if options.delete_branch {
        steps.push(FlowStep::DeleteBranch {
            branch: branch.name.clone(),
        });
    }
    if let Some(push) = push_step(config, facts, options, &subject, tag.map(|tag| &tag.name)) {
        steps.push(push);
    }
    Ok(FlowPlan {
        command: FlowCommand::Finish {
            type_id: topic.id.clone(),
            branch: branch.name.clone(),
        },
        steps,
    })
}

/// The target and chosen step 5–6 branches strictly behind their remote
/// copies: what "Fast-forward first" moves, whether or not it is ticked.
/// Empty when the options name no finishable branch.
pub fn stale_finish_branches(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
) -> Vec<String> {
    let Ok(subject) = subject(config, facts, options) else {
        return Vec::new();
    };
    std::iter::once(subject.target)
        .chain(subject.updates)
        .filter(|local| is_strictly_behind(local))
        .map(|local| local.name.clone())
        .collect()
}

fn is_strictly_behind(local: &LocalBranch) -> bool {
    local
        .remote
        .as_ref()
        .is_some_and(|copy| copy.local_is_strictly_behind())
}

fn merge_step(
    options: &FinishOptions,
    branch: &LocalBranch,
    target: &LocalBranch,
    ahead: Option<usize>,
) -> FlowStep {
    if options.method == MergeMethod::Squash {
        return FlowStep::Squash {
            branch: branch.name.clone(),
            into: target.name.clone(),
            message: options
                .squash_message
                .clone()
                .unwrap_or_else(|| default_squash_message(&branch.name, &target.name)),
            hooks: options.hooks,
        };
    }
    let fast_forward = match options.method {
        MergeMethod::MergeCommitUnlessSingle if ahead == Some(1) => MergeFastForward::Allow,
        MergeMethod::MergeCommit | MergeMethod::MergeCommitUnlessSingle | MergeMethod::Squash => {
            MergeFastForward::Never
        }
        MergeMethod::FastForward => MergeFastForward::Allow,
        MergeMethod::FastForwardOnly => MergeFastForward::Only,
    };
    FlowStep::Merge {
        branch: branch.name.clone(),
        into: target.name.clone(),
        fast_forward,
        message: match &options.merge_message {
            Some(template) => expand_template(template, &branch.name, &target.name),
            None => default_merge_message(&branch.name, &target.name),
        },
        hooks: options.hooks,
    }
}

/// Step 10: the target, the step 5–6 branches and the new tag when pushing,
/// and the remote branch's deletion when chosen; `None` with neither or
/// without a remote.
fn push_step(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
    subject: &Subject<'_>,
    tag: Option<&String>,
) -> Option<FlowStep> {
    facts.remote_branches.as_ref()?;
    let delete = facts
        .remote_branch(&subject.branch.name)
        .filter(|_| options.delete_remote)
        .map(|copy| RemoteDelete {
            branch: copy.name.clone(),
            expected: copy.tip.clone(),
        });
    if !options.push && delete.is_none() {
        return None;
    }
    let branches = if options.push {
        std::iter::once(subject.target)
            .chain(subject.updates.iter().copied())
            .map(|local| PushBranch {
                branch: local.name.clone(),
                expected: facts
                    .remote_branch(&local.name)
                    .map(|copy| copy.tip.clone()),
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(FlowStep::Push {
        remote: config.remote.clone(),
        branches,
        tag: tag.filter(|_| options.push).cloned(),
        delete,
    })
}

/// §5.4's admission checks, each naming its fix.
fn admission_blockers(
    facts: &FlowFacts,
    options: &FinishOptions,
    subject: &Subject<'_>,
    target_moves: bool,
) -> Vec<FlowBlocker> {
    let mut blockers = Vec::new();
    if let Some(worktree) = &facts.worktree {
        if !worktree.clean {
            blockers.push(FlowBlocker::DirtyWorktree);
        }
        if let Some(operation) = worktree.operation {
            blockers.push(FlowBlocker::OperationInProgress { operation });
        }
    }
    let checked_out = std::iter::once(subject.branch)
        .chain(std::iter::once(subject.target))
        .chain(subject.updates.iter().copied());
    for local in checked_out {
        if let Some(worktree) = facts.other_worktree(&local.name) {
            blockers.push(FlowBlocker::CheckedOutElsewhere {
                branch: local.name.clone(),
                worktree,
            });
        }
    }
    if let Some(copy) = &subject.branch.remote
        && copy.divergence.behind > 0
    {
        blockers.push(FlowBlocker::BehindRemote {
            branch: subject.branch.name.clone(),
            diverged: copy.divergence.ahead > 0,
        });
    }
    for local in std::iter::once(subject.target).chain(subject.updates.iter().copied()) {
        if let Some(copy) = &local.remote
            && copy.divergence.ahead > 0
            && copy.divergence.behind > 0
        {
            blockers.push(FlowBlocker::BehindRemote {
                branch: local.name.clone(),
                diverged: true,
            });
        }
    }
    let against_target = facts.topic_divergence(&subject.target.name);
    if let Some(tag) = options.tag.as_ref().filter(|_| subject.topic.tag)
        && let Some(existing) = facts.tag(&tag.name)
    {
        let already_placed = existing.tip == subject.target.tip
            && against_target.is_some_and(|divergence| divergence.ahead == 0)
            && !target_moves;
        if !already_placed {
            blockers.push(FlowBlocker::TagExists {
                tag: tag.name.clone(),
            });
        }
    }
    if options.method == MergeMethod::FastForwardOnly
        && !options.rebase_first
        && !target_moves
        && against_target.is_some_and(|divergence| divergence.behind > 0)
    {
        blockers.push(FlowBlocker::CannotFastForward {
            branch: subject.branch.name.clone(),
            into: subject.target.name.clone(),
        });
    }
    blockers
}

#[cfg(test)]
mod tests;
