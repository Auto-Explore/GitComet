//! The steps a Git Flow command takes, built from the settings and the facts
//! alone, so the preview and the run come from one list.

use crate::branch_name::is_valid_branch_name;
use crate::domain::CommitId;
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, TopicType};
use crate::git_flow::defaults::DefaultsRequest;
use crate::git_flow::facts::{FactsRequest, FlowFacts, GitOperation, LocalBranch};
use crate::git_flow::finish::{FinishOptions, finish_plan};
use crate::git_flow::integrate::{IntegrateOptions, integrate_plan};
use crate::git_flow::update::{UpdateOptions, update_plan};
use crate::git_flow::worktree_path::worktree_path;
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

/// The type `gitflow.multi-hotfix` lets open more than once.
const HOTFIX: &str = "hotfix";

/// What happened to the topic's checkout while finishing the branch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorktreeCleanup {
    Removed(PathBuf),
    Detached(PathBuf),
}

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
    /// Creates the branch checked out in a new worktree at `path`, and marks
    /// the worktree as Git Flow's with `gitflow.worktree.<branch>.managed`.
    AddWorktree {
        branch: String,
        start_point: String,
        at: CommitId,
        path: PathBuf,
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
    /// Checks out `into`, squashes `branch` onto it and commits with
    /// `message`, or with Git's squash message when it is `None`.
    Squash {
        branch: String,
        into: String,
        message: Option<String>,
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
    RemoveWorktree {
        branch: String,
        path: PathBuf,
    },
    /// Detaches HEAD in the branch's own worktree, keeping its files.
    DetachWorktree {
        branch: String,
        path: PathBuf,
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
    #[serde(default)]
    pub allow_non_fast_forward: bool,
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
            | Self::AddWorktree { .. }
            | Self::RecordBase { .. }
            | Self::Checkout { .. }
            | Self::Tag { .. }
            | Self::RemoveWorktree { .. }
            | Self::DetachWorktree { .. }
            | Self::Push { .. } => None,
        }
    }

    pub fn worktree_cleanup(&self) -> Option<WorktreeCleanup> {
        match self {
            Self::RemoveWorktree { path, .. } => Some(WorktreeCleanup::Removed(path.clone())),
            Self::DetachWorktree { path, .. } => Some(WorktreeCleanup::Detached(path.clone())),
            _ => None,
        }
    }

    /// The worktree the step creates, which opens once the command is done.
    pub fn new_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::AddWorktree { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn new_worktree_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::AddWorktree { path, .. } => Some(path),
            _ => None,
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
            Self::AddWorktree {
                branch,
                start_point,
                path,
                ..
            } => format!(
                "Create {branch} from {start_point} in a new worktree at {}",
                path.display()
            ),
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
            Self::RemoveWorktree { branch, path } => {
                format!("Remove the worktree of {branch} at {}", path.display())
            }
            Self::DetachWorktree { branch, path } => {
                format!("Detach the worktree at {} from {branch}", path.display())
            }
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
    Start {
        type_id: String,
        branch: String,
    },
    Finish {
        type_id: String,
        branch: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worktree: Option<PathBuf>,
    },
    Update {
        type_id: String,
        branch: String,
    },
    /// Merges the base branch `branch` into its parent `into`.
    Integrate {
        branch: String,
        into: String,
    },
}

impl FlowCommand {
    pub fn finish_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::Finish { worktree, .. } => worktree.as_ref(),
            _ => None,
        }
    }

    /// The branch the command works on.
    pub fn branch(&self) -> &str {
        match self {
            Self::Start { branch, .. }
            | Self::Finish { branch, .. }
            | Self::Update { branch, .. }
            | Self::Integrate { branch, .. } => branch,
        }
    }

    /// The branch Abort checks out once it has put the others back; Start
    /// made its branch, so it has none.
    pub fn abort_checkout(&self) -> Option<&str> {
        match self {
            Self::Start { .. } => None,
            Self::Finish { branch, .. }
            | Self::Update { branch, .. }
            | Self::Integrate { branch, .. } => Some(branch),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowPlan {
    pub command: FlowCommand,
    pub steps: Vec<FlowStep>,
    /// Each local branch the plan was built from, at the tip the facts read,
    /// so a commit made after the preview gives a different plan.
    pub reads: Vec<ReadTip>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadTip {
    pub branch: String,
    pub tip: CommitId,
}

/// The tips of the branches a plan reads, each once.
pub(crate) fn read_tips<'a>(branches: impl IntoIterator<Item = &'a LocalBranch>) -> Vec<ReadTip> {
    let mut reads: Vec<ReadTip> = Vec::new();
    for local in branches {
        if reads.iter().all(|read| read.branch != local.name) {
            reads.push(ReadTip {
                branch: local.name.clone(),
                tip: local.tip.clone(),
            });
        }
    }
    reads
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
    /// Check the branch out in a new worktree instead of this one.
    pub worktree: bool,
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
            worktree: topic.worktree,
        }
    }

    pub fn facts_request(&self) -> FactsRequest {
        FactsRequest {
            revisions: vec![self.start_point.trim().to_owned()],
            working_tree: true,
            ..FactsRequest::default()
        }
    }

    /// What the dialog reads: the facts, and the version its filter
    /// suggests.
    pub fn dialog_facts_request(&self) -> FactsRequest {
        FactsRequest {
            defaults: Some(DefaultsRequest::StartVersion {
                type_id: self.type_id.clone(),
            }),
            ..self.facts_request()
        }
    }
}

/// The options of any command, so one engine runs them all.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowOptions {
    Start(StartOptions),
    Finish(FinishOptions),
    Update(UpdateOptions),
    Integrate(IntegrateOptions),
}

impl FlowOptions {
    pub fn facts_request(&self) -> FactsRequest {
        match self {
            Self::Start(options) => options.facts_request(),
            Self::Finish(options) => options.facts_request(),
            Self::Update(options) => options.facts_request(),
            Self::Integrate(options) => options.facts_request(),
        }
    }

    pub fn plan(&self, config: &FlowConfig, facts: &FlowFacts) -> PlanResult {
        match self {
            Self::Start(options) => start_plan(config, facts, options),
            Self::Finish(options) => finish_plan(config, facts, options),
            Self::Update(options) => update_plan(config, facts, options),
            Self::Integrate(options) => integrate_plan(config, facts, options),
        }
    }
}

/// The dialog's one fetch, run as an ordinary fetch command.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FlowFetch {
    pub remote: String,
    pub refspecs: Vec<String>,
}

impl FlowFetch {
    pub fn covers(&self, branch: &str) -> bool {
        self.refspecs.iter().any(|spec| {
            let Some((source, _)) = spec
                .strip_prefix("+refs/heads/")
                .and_then(|spec| spec.split_once(':'))
            else {
                return false;
            };
            match source.strip_suffix('*') {
                Some(prefix) => branch.starts_with(prefix),
                None => source == branch,
            }
        })
    }

    pub fn include_branch(&mut self, branch: &str, published: &[&str]) {
        if !self.covers(branch)
            && let Some(spec) = branch_refspec(&self.remote, branch, published)
        {
            self.refspecs.push(spec);
        }
    }

    /// A fetch from the Git Flow remote, each refspec once; `None` when
    /// there is nothing to fetch.
    pub(crate) fn of(config: &FlowConfig, mut refspecs: Vec<String>) -> Option<Self> {
        let mut seen = Vec::with_capacity(refspecs.len());
        refspecs.retain(|refspec| {
            let first = !seen.contains(refspec);
            seen.push(refspec.clone());
            first
        });
        (!refspecs.is_empty()).then(|| Self {
            remote: config.remote.clone(),
            refspecs,
        })
    }
}

/// `gitflow.<type>.<command>.fetch` is not turned off.
pub(crate) fn fetch_allowed(config: &FlowConfig, type_id: &str, command: &str) -> bool {
    config.bool_option(type_id, command, "fetch") != Some(false)
}

fn branch_refspec(remote: &str, branch: &str, published: &[&str]) -> Option<String> {
    if !is_valid_branch_name(branch) {
        return None;
    }
    let wildcard = if published.contains(&branch) { "" } else { "*" };
    Some(format!(
        "+refs/heads/{branch}{wildcard}:refs/remotes/{remote}/{branch}{wildcard}"
    ))
}

pub(crate) fn branch_refspecs<'a>(
    config: &FlowConfig,
    branches: impl IntoIterator<Item = &'a str>,
    published: &[&str],
) -> Vec<String> {
    branches
        .into_iter()
        .filter_map(|branch| branch_refspec(&config.remote, branch, published))
        .collect()
}

pub(crate) fn topic_refspec(config: &FlowConfig, topic: &TopicType) -> Option<String> {
    let prefix = &topic.prefix;
    (!prefix.is_empty() && is_valid_branch_name(&format!("{prefix}x"))).then(|| {
        format!(
            "+refs/heads/{prefix}*:refs/remotes/{}/{prefix}*",
            config.remote
        )
    })
}

/// Start's one fetch brings every type's start branch the Git Flow remote
/// has, so switching type in the dialog needs no second fetch. A type with
/// `gitflow.<type>.start.fetch` false is left out. `remote_branches` lists the
/// remote's branches, `None` when there is no such remote. `None` when
/// nothing is left to fetch.
pub fn start_fetch(config: &FlowConfig, remote_branches: Option<&[&str]>) -> Option<FlowFetch> {
    let published = remote_branches?;
    let topics = config
        .topics
        .iter()
        .filter(|topic| fetch_allowed(config, &topic.id, "start"));
    let start_points = topics.clone().map(|topic| topic.start_point.as_str());
    let mut refspecs = branch_refspecs(config, start_points, published);
    refspecs.extend(topics.filter_map(|topic| topic_refspec(config, topic)));
    FlowFetch::of(config, refspecs)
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
    InvalidTag {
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
    /// This is the branch's own linked worktree, where the finish would
    /// check out the branches it merges into.
    InBranchWorktree {
        branch: String,
        main_worktree: PathBuf,
    },
    /// The branch's own worktree has uncommitted changes.
    BranchWorktreeDirty {
        branch: String,
        worktree: PathBuf,
    },
    BranchWorktreeBusy {
        branch: String,
        worktree: PathBuf,
        operation: GitOperation,
    },
    /// A rebase runs where the branch is checked out, and it is checked out
    /// in its own worktree.
    RebaseInOtherWorktree {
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
    /// The branch already has every commit of the parent it updates from.
    UpToDate {
        branch: String,
        parent: String,
    },
    /// Not a base branch that merges into a parent.
    NoParent {
        branch: String,
    },
    /// The worktree path starts with `~` and there is no home folder.
    NoHomeFolder,
    /// A filter hook the dialog's defaults went through failed.
    FilterFailed {
        filter: String,
        output: String,
    },
    /// The tag message file `gitflow.<type>.finish.messagefile` names can't
    /// be read.
    MessageFileUnreadable {
        path: String,
        message: String,
    },
    /// The new worktree's path already holds something, which `git worktree
    /// add` refuses.
    WorktreePathTaken {
        path: PathBuf,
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
            Self::InvalidTag { tag } if tag.is_empty() => write!(f, "Enter a tag name."),
            Self::InvalidTag { tag } => write!(f, "\"{tag}\" is not a valid tag name."),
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
                "{branch} is checked out in {}. Switch that worktree to another branch first.",
                worktree.display()
            ),
            Self::InBranchWorktree {
                branch,
                main_worktree,
            } => write!(
                f,
                "This is the worktree of {branch}. Finish from the main worktree at {}.",
                main_worktree.display()
            ),
            Self::BranchWorktreeDirty { branch, worktree } => write!(
                f,
                "The worktree of {branch} at {} has uncommitted changes. Commit or stash them there first.",
                worktree.display()
            ),
            Self::BranchWorktreeBusy {
                branch,
                worktree,
                operation,
            } => write!(
                f,
                "A {operation} is in progress in the worktree of {branch} at {}. Finish or abort it there first.",
                worktree.display()
            ),
            Self::RebaseInOtherWorktree { branch, worktree } => write!(
                f,
                "{branch} is checked out in {}, so it can't be rebased first. Untick Rebase first.",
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
            Self::UpToDate { branch, parent } => {
                write!(f, "{branch} is up to date with {parent}.")
            }
            Self::NoParent { branch } => {
                write!(f, "{branch} has no parent branch to integrate into.")
            }
            Self::NoHomeFolder => write!(
                f,
                "The worktree path starts with ~, but there is no home folder. Change gitflow.worktreePath."
            ),
            Self::FilterFailed { filter, output } if output.is_empty() => {
                write!(f, "The filter hook {filter} failed.")
            }
            Self::FilterFailed { filter, output } => {
                write!(f, "The filter hook {filter} failed: {output}")
            }
            Self::MessageFileUnreadable { path, message } => {
                write!(f, "The tag message file {path} can't be read: {message}")
            }
            Self::WorktreePathTaken { path } => write!(
                f,
                "{} already exists. Move it away or change gitflow.worktreePath.",
                path.display()
            ),
        }
    }
}

pub type PlanResult = Result<FlowPlan, Vec<FlowBlocker>>;

/// The name as typed, with spaces turned into hyphens.
pub fn normalize_name(name: &str) -> String {
    name.trim().replace(' ', "-")
}

fn start_branch<'a>(facts: &'a FlowFacts, input: &str) -> Option<&'a LocalBranch> {
    let name = input.trim();
    match name.strip_prefix("refs/") {
        Some(reference) => facts.branch(reference.strip_prefix("heads/")?),
        None => facts.branch(name),
    }
}

/// The most steps a start plan holds: fast-forward, create, record the base
/// and check out. The Start dialog keeps room for them.
pub const START_MAX_STEPS: usize = 4;

/// §5.3: fast-forward a stale start branch if asked, create the branch,
/// record its base, and check it out, here or in a new worktree.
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
    blockers.extend(facts.defaults_blocker().cloned());
    let open = open_branches(config, topic, facts);
    if !open.is_empty() && !options.allow_another {
        blockers.push(FlowBlocker::AnotherOpen {
            type_id: topic.id.clone(),
            open,
        });
    }
    let mut new_worktree = None;
    if options.worktree {
        new_worktree = worktree_path(config, &branch, &facts.main_worktree, facts.home.as_deref());
        if new_worktree.is_none() {
            blockers.push(FlowBlocker::NoHomeFolder);
        }
    }
    if !options.worktree
        && let Some(operation) = facts.worktree.as_ref().and_then(|tree| tree.operation)
    {
        blockers.push(FlowBlocker::OperationInProgress { operation });
    }
    let start_point = options.start_point.trim();
    let local = start_branch(facts, start_point);
    let Some(start) = local
        .map(|branch| &branch.tip)
        .or_else(|| {
            if start_point.starts_with("refs/heads/")
                && crate::branch_name::is_valid_ref_name(start_point)
            {
                None
            } else {
                facts.revision(start_point)
            }
        })
        .cloned()
    else {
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
    let in_a_new_worktree = new_worktree.is_some();
    match new_worktree {
        Some(path) => steps.push(FlowStep::AddWorktree {
            branch: branch.clone(),
            start_point: start_point.to_owned(),
            at,
            path,
        }),
        None => steps.push(FlowStep::CreateBranch {
            branch: branch.clone(),
            start_point: start_point.to_owned(),
            at,
        }),
    }
    steps.push(FlowStep::RecordBase {
        branch: branch.clone(),
        base: local
            .map_or(&topic.start_point, |branch| &branch.name)
            .clone(),
    });
    if !in_a_new_worktree {
        steps.push(FlowStep::Checkout {
            branch: branch.clone(),
        });
    }
    Ok(FlowPlan {
        command: FlowCommand::Start {
            type_id: topic.id.clone(),
            branch,
        },
        steps,
        reads: read_tips(local),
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
    start_branch(facts, start_point).filter(|branch| {
        branch
            .remote
            .as_ref()
            .is_some_and(|copy| copy.local_is_strictly_behind())
    })
}

#[cfg(test)]
mod tests;
