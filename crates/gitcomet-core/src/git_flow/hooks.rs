//! Git Flow's hooks (§5.8): which script runs, with what
//! arguments and environment. Arguments follow git-flow AVH and the
//! environment git-flow-next. Where the scripts live and how they run is the
//! backend's.

use crate::git_flow::config::FlowConfig;
use crate::git_flow::finish::short_name;
use crate::git_flow::plan::{FlowCommand, FlowPlan, FlowStep, UpdateSource};
use crate::services::CommandOutput;

const START: &str = "start";
const FINISH: &str = "finish";
const UPDATE: &str = "update";

/// One script to run from the hooks directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FlowHookRequest {
    /// The script's file name.
    pub name: String,
    pub args: Vec<String>,
    /// Added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// `gitflow.path.hooks`, which comes before Git's own hooks directory.
    pub hooks_path: Option<String>,
}

/// What the hooks of one Start, Finish or Update are told.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HookContext {
    action: &'static str,
    type_id: String,
    branch: String,
    short_name: String,
    base: String,
    origin: String,
    /// The short name, for a type that tags: git-flow-next's `VERSION`.
    version: Option<String>,
    /// AVH's first argument: the tag name for a type that tags, else the
    /// short name.
    name: String,
    hooks_path: Option<String>,
}

impl HookContext {
    /// The plan's hooks; `None` for Integrate, which has none.
    pub fn of(config: &FlowConfig, plan: &FlowPlan) -> Option<Self> {
        let (action, type_id, branch) = match &plan.command {
            FlowCommand::Start { type_id, branch } => (START, type_id, branch),
            FlowCommand::Finish { type_id, branch } => (FINISH, type_id, branch),
            FlowCommand::Update { type_id, branch } => (UPDATE, type_id, branch),
            FlowCommand::Integrate { .. } => return None,
        };
        let topic = config.topics.iter().find(|topic| topic.id == *type_id)?;
        let short_name = short_name(config, topic, branch).to_owned();
        let version = topic.tag.then(|| short_name.clone());
        Some(Self {
            action,
            type_id: type_id.clone(),
            branch: branch.clone(),
            name: match &version {
                Some(version) => format!("{}{version}", topic.tag_prefix),
                None => short_name.clone(),
            },
            short_name,
            base: base(plan).unwrap_or_default().to_owned(),
            origin: config.remote.clone(),
            version,
            hooks_path: config.hooks_path.clone(),
        })
    }

    /// `pre-flow-<type>-<action>`, which stops the command when it fails.
    pub fn pre(&self) -> FlowHookRequest {
        self.request("pre", Vec::new())
    }

    /// `post-flow-<type>-<action>`, told the command's exit code.
    pub fn post(&self, exit_code: i32) -> FlowHookRequest {
        self.request(
            "post",
            vec![("EXIT_CODE".to_owned(), exit_code.to_string())],
        )
    }

    fn request(&self, phase: &str, extra: Vec<(String, String)>) -> FlowHookRequest {
        let mut args = vec![self.name.clone(), self.origin.clone(), self.branch.clone()];
        if self.action != FINISH {
            args.push(self.base.clone());
        }
        let mut env = vec![
            ("BRANCH".to_owned(), self.branch.clone()),
            ("BRANCH_NAME".to_owned(), self.short_name.clone()),
            ("BRANCH_TYPE".to_owned(), self.type_id.clone()),
            ("BASE_BRANCH".to_owned(), self.base.clone()),
            ("ORIGIN".to_owned(), self.origin.clone()),
        ];
        env.extend(
            self.version
                .clone()
                .map(|version| ("VERSION".to_owned(), version)),
        );
        env.extend(extra);
        FlowHookRequest {
            name: format!("{phase}-flow-{}-{}", self.type_id, self.action),
            args,
            env,
            hooks_path: self.hooks_path.clone(),
        }
    }
}

/// The base branch the plan works against: where a start began, where a
/// finish merges into, where an update takes its parent's commits from.
fn base(plan: &FlowPlan) -> Option<&str> {
    let branch = plan.command.branch();
    plan.steps.iter().find_map(|step| match step {
        FlowStep::RecordBase { base, .. } => Some(base.as_str()),
        FlowStep::Merge {
            branch: merged,
            into,
            ..
        } if merged == branch => Some(into.as_str()),
        FlowStep::Squash {
            branch: merged,
            into,
            ..
        } if merged == branch => Some(into.as_str()),
        FlowStep::Merge {
            branch: parent,
            into,
            ..
        } if into == branch => Some(parent.as_str()),
        FlowStep::Rebase {
            branch: moved,
            onto,
            ..
        } if moved == branch => Some(onto.as_str()),
        FlowStep::Update {
            branch: updated,
            source: UpdateSource::Branch(parent),
            ..
        } if updated == branch => Some(parent.as_str()),
        _ => None,
    })
}

/// What a script printed, stdout then stderr.
pub fn script_output(output: &CommandOutput) -> String {
    [output.stdout.trim(), output.stderr.trim()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
