//! Finish (§5.4): its options and their defaults, its target, and its plan,
//! built from the settings and the facts alone.

use crate::git_flow::admission::{
    behind_its_copy, branch_worktree_blockers, checked_out_elsewhere, diverged_from_its_copy,
    fast_forward_steps, is_strictly_behind, push_branch, tag_blocker, topic_branch,
    worktree_blockers,
};
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, MergeStrategy, TopicType};
use crate::git_flow::defaults::{DefaultsRequest, FlowDefaults};
use crate::git_flow::facts::{BranchWorktree, FactsRequest, FlowFacts, LocalBranch};
use crate::git_flow::messages::{default_merge_message, default_update_message, expand_template};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowPlan, FlowStep, PlanResult, RemoteDelete,
    UpdateSource, branch_refspecs, fetch_allowed, read_tips, topic_refspec,
};
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    pub remove_worktree: bool,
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
            let (name, message) = match &facts.defaults {
                Some(FlowDefaults::FinishTag(Some(read))) => {
                    (read.name.clone(), read.message.clone())
                }
                _ => {
                    let name = tag_name(topic, short_name(config, topic, branch));
                    let message =
                        configured_tag_message(config, topic).unwrap_or_else(|| name.clone());
                    (name, message)
                }
            };
            FinishTag {
                message,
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
        let delete_branch = !(flag("keep") || flag("keeplocal"));
        Self {
            type_id: topic.id.clone(),
            branch: branch.to_owned(),
            method: default_merge_method(config, topic),
            rebase_first: default_rebase_first(config, topic),
            tag,
            update,
            update_from_branch: flag("nobackmerge"),
            delete_branch,
            remove_worktree: delete_branch
                && branch_worktree(facts, branch)
                    .is_some_and(|tree| tree.managed && tree.removable(&facts.main_worktree)),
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
        FactsRequest::for_finish(&self.branch)
    }

    /// What the dialog for finishing `branch` of `type_id` reads: the facts,
    /// and the tag name and message its filters and message file give.
    pub fn dialog_facts_request(type_id: &str, branch: &str) -> FactsRequest {
        FactsRequest {
            defaults: Some(DefaultsRequest::FinishTag {
                type_id: type_id.to_owned(),
                branch: branch.to_owned(),
            }),
            ..FactsRequest::for_finish(branch)
        }
    }
}

/// `<tag prefix><version>`.
pub(crate) fn tag_name(topic: &TopicType, version: &str) -> String {
    format!("{}{version}", topic.tag_prefix)
}

/// `gitflow.<type>.finish.message`, when set.
pub(crate) fn configured_tag_message(config: &FlowConfig, topic: &TopicType) -> Option<String> {
    config
        .string_option(&topic.id, FINISH, "message")
        .filter(|message| !message.is_empty())
        .map(str::to_owned)
}

/// The name after the type's prefix.
pub(crate) fn short_name<'a>(
    config: &'a FlowConfig,
    topic: &TopicType,
    branch: &'a str,
) -> &'a str {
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

/// Prefer the target's checkout. A linked topic with a free target needs a
/// separate place to merge so its own worktree can be kept or removed.
pub fn finish_worktree<'a>(
    facts: &'a FlowFacts,
    branch: &str,
    target: &str,
) -> Option<&'a PathBuf> {
    facts.worktree_of(target).or_else(|| {
        facts
            .worktree_of(branch)
            .filter(|path| **path != facts.main_worktree)
            .map(|_| &facts.main_worktree)
    })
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
    if !fetch_allowed(config, &topic.id, FINISH) {
        return None;
    }
    let mut refspecs = branch_refspecs(
        config,
        std::iter::once(branch).chain(config.bases.iter().map(|base| base.name.as_str())),
        published,
    );
    refspecs.extend(step_six_types(config, topic).filter_map(|other| topic_refspec(config, other)));
    FlowFetch::of(config, refspecs)
}

/// §5.4's plan for a fresh finish, with the admission checks as blockers.
pub fn finish_plan(config: &FlowConfig, facts: &FlowFacts, options: &FinishOptions) -> PlanResult {
    plan(config, facts, options, None)
}

/// The plan for continuing another tool's paused finish: no admission checks,
/// and nothing fast-forwarded.
pub fn resume_finish_plan(
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
    parent: &str,
) -> PlanResult {
    let options = FinishOptions {
        fast_forward_stale: false,
        delete_remote: false,
        push: false,
        remove_worktree: false,
        ..options.clone()
    };
    plan(config, facts, &options, Some(parent))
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
    parent: Option<&str>,
) -> Result<Subject<'a>, Vec<FlowBlocker>> {
    let never_finished = |topic: &&TopicType| topic.upstream_strategy == MergeStrategy::None;
    if let Some(topic) = config
        .topics
        .iter()
        .find(|topic| topic.id == options.type_id)
        .filter(never_finished)
    {
        return Err(vec![FlowBlocker::NotFinishable {
            type_id: topic.id.clone(),
        }]);
    }
    let (topic, branch) = topic_branch(config, facts, &options.type_id, &options.branch)?;
    let (target_name, candidates) = match parent {
        Some(parent) => (
            parent.to_owned(),
            UpdateCandidates {
                bases: options.update.clone(),
                open: Vec::new(),
            },
        ),
        None => {
            let target = finish_target(topic, &branch.name, facts);
            let candidates = update_candidates(config, topic, &target, facts);
            (target, candidates)
        }
    };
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
    parent: Option<&str>,
) -> PlanResult {
    let subject = subject(config, facts, options, parent)?;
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
    let behind_target = against_target.map(|divergence| divergence.behind);
    let rebases = options.rebase_first && (target_moves || behind_target != Some(0));
    if parent.is_none() {
        let blockers = admission_blockers(facts, options, &subject, target_moves, rebases);
        if !blockers.is_empty() {
            return Err(blockers);
        }
    }

    let mut steps = fast_forward_steps(&stale);
    if rebases {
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
    if let Some(worktree) = branch_worktree(facts, &branch.name) {
        if options.remove_worktree && worktree.removable(&facts.main_worktree) {
            steps.push(FlowStep::RemoveWorktree {
                branch: branch.name.clone(),
                path: worktree.path.clone(),
            });
        } else if options.delete_branch {
            steps.push(FlowStep::DetachWorktree {
                branch: branch.name.clone(),
                path: worktree.path.clone(),
            });
        }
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
            worktree: finish_worktree(facts, &branch.name, &target.name).cloned(),
        },
        steps,
        reads: read_tips(
            [*branch, *target]
                .into_iter()
                .chain(subject.updates.iter().copied()),
        ),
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
    let Ok(subject) = subject(config, facts, options, None) else {
        return Vec::new();
    };
    std::iter::once(subject.target)
        .chain(subject.updates)
        .filter(|local| is_strictly_behind(local))
        .map(|local| local.name.clone())
        .collect()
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
            message: options.squash_message.clone(),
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

/// The worktree other than this one that has `branch` checked out.
pub fn branch_worktree<'a>(facts: &'a FlowFacts, branch: &str) -> Option<&'a BranchWorktree> {
    facts
        .topic
        .as_ref()
        .filter(|topic| topic.branch == branch)?
        .worktree
        .as_ref()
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
            .map(|local| push_branch(facts, local, options.fast_forward_stale))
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

/// Finishing from inside the branch's own linked worktree would check the
/// target out there; the main worktree is where it belongs.
fn in_branch_worktree(facts: &FlowFacts, branch: &str) -> Option<FlowBlocker> {
    if facts.head.as_deref() != Some(branch) {
        return None;
    }
    facts
        .worktrees_of(branch)
        .iter()
        .any(|path| *path != facts.main_worktree)
        .then(|| FlowBlocker::InBranchWorktree {
            branch: branch.to_owned(),
            main_worktree: facts.main_worktree.clone(),
        })
}

/// §5.4's admission checks, each naming its fix.
fn admission_blockers(
    facts: &FlowFacts,
    options: &FinishOptions,
    subject: &Subject<'_>,
    target_moves: bool,
    rebases: bool,
) -> Vec<FlowBlocker> {
    let merged_into = std::iter::once(subject.target).chain(subject.updates.iter().copied());
    let destination = finish_worktree(facts, &subject.branch.name, &subject.target.name);
    let mut blockers = match (&facts.head, destination, &facts.worktree) {
        (Some(head), Some(path), Some(state)) => branch_worktree_blockers(head, path, state),
        _ => worktree_blockers(facts),
    };
    blockers.extend(facts.defaults_blocker().cloned());
    let elsewhere: Vec<FlowBlocker> = checked_out_elsewhere(facts, merged_into.clone()).collect();
    if elsewhere.is_empty() {
        blockers.extend(in_branch_worktree(facts, &subject.branch.name));
    }
    blockers.extend(elsewhere);
    if let Some(worktree) = branch_worktree(facts, &subject.branch.name) {
        blockers.extend(branch_worktree_blockers(
            &subject.branch.name,
            &worktree.path,
            &worktree.state,
        ));
        if rebases {
            blockers.push(FlowBlocker::RebaseInOtherWorktree {
                branch: subject.branch.name.clone(),
                worktree: worktree.path.clone(),
            });
        }
    }
    blockers.extend(behind_its_copy(subject.branch));
    blockers.extend(merged_into.filter_map(diverged_from_its_copy));
    let against_target = facts.topic_divergence(&subject.target.name);
    if let Some(tag) = options.tag.as_ref().filter(|_| subject.topic.tag) {
        let nothing_to_merge =
            against_target.is_some_and(|divergence| divergence.ahead == 0) && !target_moves;
        blockers.extend(tag_blocker(
            facts,
            &tag.name,
            subject.target,
            nothing_to_merge,
        ));
    }
    if options.method == MergeMethod::FastForwardOnly
        && !options.rebase_first
        && !target_moves
        && against_target.is_some_and(|divergence| divergence.ahead > 0 && divergence.behind > 0)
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
