//! The steps a Git Flow command takes, built from the settings and the facts
//! alone, so the preview and the run come from one list.

use crate::branch_name::is_valid_branch_name;
use crate::domain::CommitId;
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, TopicType};
use crate::git_flow::facts::{FactsRequest, FlowFacts, LocalBranch};
use std::fmt;

/// The type `gitflow.multi-hotfix` lets open more than once.
const HOTFIX: &str = "hotfix";

/// One step of a command. Each carries every commit id it consumes or
/// produces, so two plans are equal only when they would do the same thing.
#[derive(Clone, Debug, Eq, PartialEq)]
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
}

impl FlowStep {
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
        }
    }
}

/// What a plan does, for the command log and the hooks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowCommand {
    Start { type_id: String, branch: String },
}

impl FlowCommand {
    /// The branch the command works on.
    pub fn branch(&self) -> &str {
        match self {
            Self::Start { branch, .. } => branch,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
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
        }
    }
}

/// The options of any command, so one engine runs them all.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowOptions {
    Start(StartOptions),
}

impl FlowOptions {
    pub fn facts_request(&self) -> FactsRequest {
        match self {
            Self::Start(options) => options.facts_request(),
        }
    }

    pub fn plan(&self, config: &FlowConfig, facts: &FlowFacts) -> PlanResult {
        match self {
            Self::Start(options) => start_plan(config, facts, options),
        }
    }
}

/// The dialog's one fetch, run as an ordinary fetch command.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FlowFetch {
    pub remote: String,
    pub refspecs: Vec<String>,
}

/// Start's one fetch brings every type's start branch from the Git Flow
/// remote, so switching type in the dialog needs no second fetch. A type with
/// `gitflow.<type>.start.fetch` false is left out; `None` when none is left or
/// there is no such remote.
pub fn start_fetch(config: &FlowConfig, has_remote: bool) -> Option<FlowFetch> {
    if !has_remote {
        return None;
    }
    let mut refspecs: Vec<String> = Vec::new();
    for topic in &config.topics {
        let refspec = format!(
            "+refs/heads/{0}:refs/remotes/{1}/{0}",
            topic.start_point, config.remote
        );
        if config.bool_option(&topic.id, "start", "fetch") != Some(false)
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
