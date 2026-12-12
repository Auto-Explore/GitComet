//! The steps a Git Flow command takes, built from the settings and the facts
//! alone, so the preview and the run come from one list.

use crate::branch_name::is_valid_branch_name;
use crate::domain::CommitId;
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, TopicType};
use crate::git_flow::facts::{FactsRequest, FlowFacts, GitOperation, LocalBranch};
use crate::git_flow::finish::{FinishOptions, finish_plan};
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

/// The type `gitflow.multi-hotfix` lets open more than once.
const HOTFIX: &str = "hotfix";

/// One step of a command. Each carries every commit id it consumes or
/// produces that the facts know, so two plans are equal only when they would
/// do the same thing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowStep {
    /// Moves a local branch to its remote copy's tip as the facts read it.
    FastForward {
        branch: String,
        from: CommitId,
        to: CommitId,
    },
    CreateBranch {
        branch: String,
        /// The start point as given, for the preview.
        start_point: String,
        at: CommitId,
    },
    /// Writes `gitflow.branch.<branch>.base`.
    RecordBase {
        branch: String,
        base: String,
    },
    Checkout {
        branch: String,
    },
    /// Checks out `branch` and rebases it onto `onto`.
    Rebase {
        branch: String,
        onto: String,
        from: CommitId,
    },
    /// Checks out `into` and merges `branch`.
    Merge {
        branch: String,
        into: String,
        fast_forward: MergeFastForward,
        message: String,
        hooks: GitHooks,
    },
    /// Checks out `into`, squashes `branch` onto it and commits.
    Squash {
        branch: String,
        into: String,
        message: String,
        hooks: GitHooks,
    },
    /// Tags `on`'s tip with an annotated tag.
    Tag {
        tag: String,
        on: String,
        message: String,
        signing: TagSigning,
    },
    /// Checks out `branch` and merges `source` with a merge commit.
    Update {
        branch: String,
        source: UpdateSource,
        message: String,
        hooks: GitHooks,
    },
    /// Deletes the local branch and its `base` and `managed` keys.
    DeleteBranch {
        branch: String,
    },
    /// One atomic push.
    Push {
        remote: String,
        branches: Vec<PushBranch>,
        tag: Option<String>,
        delete: Option<RemoteDelete>,
    },
}

/// What a finish's steps 5 and 6 merge.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateSource {
    Tag(String),
    Branch(String),
}

impl fmt::Display for UpdateSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tag(tag) => write!(f, "tag {tag}"),
            Self::Branch(branch) => f.write_str(branch),
        }
    }
}

/// A local branch the push sends, with the remote value its lease expects;
/// `None` when the remote lacks it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushBranch {
    pub branch: String,
    pub expected: Option<CommitId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteDelete {
    pub branch: String,
    pub expected: CommitId,
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn merge_kind(fast_forward: MergeFastForward) -> &'static str {
    match fast_forward {
        MergeFastForward::Never => "merge commit",
        MergeFastForward::Allow => "fast-forward when possible",
        MergeFastForward::Only => "fast-forward only",
    }
}

impl FlowStep {
    /// The local branch the step can move, which Abort puts back.
    pub fn moved_branch(&self) -> Option<&str> {
        match self {
            Self::FastForward { branch, .. }
            | Self::Rebase { branch, .. }
            | Self::Update { branch, .. }
            | Self::DeleteBranch { branch } => Some(branch),
            Self::Merge { into, .. } | Self::Squash { into, .. } => Some(into),
            Self::CreateBranch { .. }
            | Self::RecordBase { .. }
            | Self::Checkout { .. }
            | Self::Tag { .. }
            | Self::Push { .. } => None,
        }
    }

    /// The step as the preview lists it.
    pub fn describe(&self) -> String {
        match self {
            Self::FastForward { branch, .. } => format!("Fast-forward {branch}"),
            Self::CreateBranch {
                branch,
                start_point,
                ..
            } => format!("Create {branch} from {start_point}"),
            Self::RecordBase { branch, base } => format!("Record {base} as the base of {branch}"),
            Self::Checkout { branch } => format!("Check out {branch}"),
            Self::Rebase { branch, onto, .. } => format!("Rebase {branch} onto {onto}"),
            Self::Merge {
                branch,
                into,
                fast_forward,
                ..
            } => format!("Merge {branch} into {into} ({})", merge_kind(*fast_forward)),
            Self::Squash { branch, into, .. } => format!("Squash {branch} into {into}"),
            Self::Tag { tag, .. } => format!("Tag {tag}"),
            Self::Update { branch, source, .. } => format!("Merge {source} into {branch}"),
            Self::DeleteBranch { branch } => format!("Delete {branch}"),
            Self::Push {
                remote,
                branches,
                tag,
                delete,
            } => {
                let pushed: Vec<&str> = branches
                    .iter()
                    .map(|branch| branch.branch.as_str())
                    .chain(tag.as_deref())
                    .collect();
                match (pushed.is_empty(), delete) {
                    (false, None) => format!("Push {} to {remote}", and_list(&pushed)),
                    (false, Some(delete)) => format!(
                        "Push {} to {remote} and delete {} there",
                        and_list(&pushed),
                        delete.branch
                    ),
                    (true, Some(delete)) => format!("Delete {} on {remote}", delete.branch),
                    (true, None) => format!("Push nothing to {remote}"),
                }
            }
        }
    }
}

/// What a plan does, for the command log and the hooks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowCommand {
    Start { type_id: String, branch: String },
    Finish { type_id: String, branch: String },
}

impl FlowCommand {
    /// The branch the command works on.
    pub fn branch(&self) -> &str {
        match self {
            Self::Start { branch, .. } | Self::Finish { branch, .. } => branch,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowPlan {
    pub command: FlowCommand,
    pub steps: Vec<FlowStep>,
}

/// What the Start dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartOptions {
    pub type_id: String,
    /// The name after the type's prefix.
    pub name: String,
    /// A branch, tag or commit.
    pub start_point: String,
    /// Fast-forward a start branch that is strictly behind its remote copy.
    pub fast_forward: bool,
    /// The user agreed to open a second branch of a tagged type.
    pub allow_another: bool,
}

impl StartOptions {
    /// The options for `type_id` with its configured start point.
    pub fn new(topic: &TopicType, name: impl Into<String>) -> Self {
        Self {
            type_id: topic.id.clone(),
            name: name.into(),
            start_point: topic.start_point.clone(),
            fast_forward: true,
            allow_another: false,
        }
    }

    pub fn facts_request(&self) -> FactsRequest {
        FactsRequest {
            revisions: vec![self.start_point.trim().to_owned()],
            ..FactsRequest::default()
        }
    }
}

/// The options of any command, so one engine runs them all.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowOptions {
    Start(StartOptions),
    Finish(FinishOptions),
}

impl FlowOptions {
    pub fn facts_request(&self) -> FactsRequest {
        match self {
            Self::Start(options) => options.facts_request(),
            Self::Finish(options) => options.facts_request(),
        }
    }

    pub fn plan(&self, config: &FlowConfig, facts: &FlowFacts) -> PlanResult {
        match self {
            Self::Start(options) => start_plan(config, facts, options),
            Self::Finish(options) => finish_plan(config, facts, options),
        }
    }
}

/// The dialog's one fetch, run as an ordinary fetch command.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FlowFetch {
    pub remote: String,
    pub refspecs: Vec<String>,
}

/// Start's one fetch brings every type's start branch the Git Flow remote
/// has, so switching type in the dialog needs no second fetch. A type with
/// `gitflow.<type>.start.fetch` false is left out. `remote_branches` lists the
/// remote's branches, `None` when there is no such remote; a branch the remote
/// lacks would fail the whole fetch. `None` when nothing is left to fetch.
pub fn start_fetch(config: &FlowConfig, remote_branches: Option<&[&str]>) -> Option<FlowFetch> {
    let published = remote_branches?;
    let mut refspecs: Vec<String> = Vec::new();
    for topic in &config.topics {
        let refspec = format!(
            "+refs/heads/{0}:refs/remotes/{1}/{0}",
            topic.start_point, config.remote
        );
        if config.bool_option(&topic.id, "start", "fetch") != Some(false)
            && published.contains(&topic.start_point.as_str())
            && !refspecs.contains(&refspec)
        {
            refspecs.push(refspec);
        }
    }
    (!refspecs.is_empty()).then(|| FlowFetch {
        remote: config.remote.clone(),
        refspecs,
    })
}

/// Why a command cannot run as asked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowBlocker {
    UnknownType {
        type_id: String,
    },
    EmptyName,
    InvalidName {
        branch: String,
    },
    BranchExists {
        branch: String,
    },
    /// Only the remote has it; the dialog offers to check that one out.
    RemoteBranchExists {
        remote: String,
        branch: String,
    },
    TagExists {
        tag: String,
    },
    UnknownStartPoint {
        start_point: String,
    },
    /// A branch of this tagged type is open; starting another needs a yes.
    AnotherOpen {
        type_id: String,
        open: Vec<String>,
    },
    /// The type, like AVH's support, is never finished.
    NotFinishable {
        type_id: String,
    },
    MissingBranch {
        branch: String,
    },
    MissingTag {
        tag: String,
    },
    WrongType {
        branch: String,
        type_id: String,
    },
    DirtyWorktree,
    OperationInProgress {
        operation: GitOperation,
    },
    CheckedOutElsewhere {
        branch: String,
        worktree: PathBuf,
    },
    /// Behind its remote copy, or diverged from it when `diverged`.
    BehindRemote {
        branch: String,
        diverged: bool,
    },
    CannotFastForward {
        branch: String,
        into: String,
    },
}

impl fmt::Display for FlowBlocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType { type_id } => write!(f, "There is no {type_id} branch type."),
            Self::EmptyName => write!(f, "Enter a name."),
            Self::InvalidName { branch } => write!(f, "\"{branch}\" is not a valid branch name."),
            Self::BranchExists { branch } => write!(f, "{branch} already exists."),
            Self::RemoteBranchExists { remote, branch } => {
                write!(f, "{branch} already exists on {remote}.")
            }
            Self::TagExists { tag } => write!(f, "The tag {tag} already exists."),
            Self::UnknownStartPoint { start_point } => {
                write!(f, "\"{start_point}\" is not a branch, tag or commit.")
            }
            Self::AnotherOpen { open, .. } => write!(f, "{} is still open.", open.join(", ")),
            Self::NotFinishable { type_id } => {
                write!(f, "{type_id} branches are never finished.")
            }
            Self::MissingBranch { branch } => write!(f, "{branch} doesn't exist."),
            Self::MissingTag { tag } => write!(f, "The tag {tag} doesn't exist."),
            Self::WrongType { branch, type_id } => {
                write!(f, "{branch} is not a {type_id} branch.")
            }
            Self::DirtyWorktree => write!(f, "Commit or stash your changes first."),
            Self::OperationInProgress { operation } => {
                write!(f, "Finish or abort the {operation} in progress first.")
            }
            Self::CheckedOutElsewhere { branch, worktree } => write!(
                f,
                "{branch} is checked out in {}. Finish from there.",
                worktree.display()
            ),
            Self::BehindRemote {
                branch,
                diverged: false,
            } => write!(f, "{branch} is behind its remote copy. Pull first."),
            Self::BehindRemote {
                branch,
                diverged: true,
            } => write!(f, "{branch} and its remote copy have diverged. Pull first."),
            Self::CannotFastForward { branch, into } => write!(
                f,
                "{into} can't fast-forward to {branch}. Rebase first or choose another merge method."
            ),
        }
    }
}

pub type PlanResult = Result<FlowPlan, Vec<FlowBlocker>>;

/// The name as typed, with spaces turned into hyphens.
pub fn normalize_name(name: &str) -> String {
    name.trim().replace(' ', "-")
}

/// The branch `gitflow.branch.<branch>.base` names: the start point when it
/// is a local branch, else the type's start point.
fn base_branch(topic: &TopicType, start_point: &str, facts: &FlowFacts) -> String {
    match facts.branch(start_point) {
        Some(branch) => branch.name.clone(),
        None => topic.start_point.clone(),
    }
}

/// §5.3: fast-forward a stale start branch if asked, create the branch,
/// record its base, and check it out.
pub fn start_plan(config: &FlowConfig, facts: &FlowFacts, options: &StartOptions) -> PlanResult {
    let Some(topic) = config.topics.iter().find(|t| t.id == options.type_id) else {
        return Err(vec![FlowBlocker::UnknownType {
            type_id: options.type_id.clone(),
        }]);
    };
    let mut blockers = Vec::new();
    let name = normalize_name(&options.name);
    let branch = format!("{}{name}", topic.prefix);
    if name.is_empty() {
        blockers.push(FlowBlocker::EmptyName);
    } else if !is_valid_branch_name(&branch) {
        blockers.push(FlowBlocker::InvalidName {
            branch: branch.clone(),
        });
    } else if facts.branch(&branch).is_some() {
        blockers.push(FlowBlocker::BranchExists {
            branch: branch.clone(),
        });
    } else if facts.remote_branch(&branch).is_some() {
        blockers.push(FlowBlocker::RemoteBranchExists {
            remote: config.remote.clone(),
            branch: branch.clone(),
        });
    }
    let tag = format!("{}{name}", topic.tag_prefix);
    if topic.tag && !name.is_empty() && facts.tag(&tag).is_some() {
        blockers.push(FlowBlocker::TagExists { tag });
    }
    let open = open_branches(config, topic, facts);
    if !open.is_empty() && !options.allow_another {
        blockers.push(FlowBlocker::AnotherOpen {
            type_id: topic.id.clone(),
            open,
        });
    }
    let start_point = options.start_point.trim();
    let Some(start) = facts.revision(start_point).cloned() else {
        blockers.push(FlowBlocker::UnknownStartPoint {
            start_point: start_point.to_owned(),
        });
        return Err(blockers);
    };
    if !blockers.is_empty() {
        return Err(blockers);
    }

    let mut steps = Vec::new();
    let mut at = start;
    if let Some(local) = stale_start_branch(facts, start_point).filter(|_| options.fast_forward)
        && let Some(copy) = &local.remote
    {
        steps.push(FlowStep::FastForward {
            branch: local.name.clone(),
            from: local.tip.clone(),
            to: copy.tip.clone(),
        });
        at = copy.tip.clone();
    }
    steps.push(FlowStep::CreateBranch {
        branch: branch.clone(),
        start_point: start_point.to_owned(),
        at,
    });
    steps.push(FlowStep::RecordBase {
        branch: branch.clone(),
        base: base_branch(topic, start_point, facts),
    });
    steps.push(FlowStep::Checkout {
        branch: branch.clone(),
    });
    Ok(FlowPlan {
        command: FlowCommand::Start {
            type_id: topic.id.clone(),
            branch,
        },
        steps,
    })
}

/// The open branches of a tagged type that asks before another one starts:
/// every tagged type, except hotfixes under `gitflow.multi-hotfix`.
pub fn open_branches(config: &FlowConfig, topic: &TopicType, facts: &FlowFacts) -> Vec<String> {
    if !topic.tag || (config.multi_hotfix && topic.id == HOTFIX) {
        return Vec::new();
    }
    facts
        .branches
        .iter()
        .filter(|branch| {
            matches!(classify(&branch.name, config), FlowRole::Topic { topic: found, .. } if found.id == topic.id)
        })
        .map(|branch| branch.name.clone())
        .collect()
}

/// The start branch the dialog offers to fast-forward first: the start
/// point when it is a local branch strictly behind its remote copy.
pub fn stale_start_branch<'a>(facts: &'a FlowFacts, start_point: &str) -> Option<&'a LocalBranch> {
    facts.branch(start_point.trim()).filter(|branch| {
        branch
            .remote
            .as_ref()
            .is_some_and(|copy| copy.local_is_strictly_behind())
    })
}

#[cfg(test)]
mod tests;
