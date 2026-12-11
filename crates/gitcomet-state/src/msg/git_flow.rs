use super::InternalMsg;
use crate::model::RepoId;
use gitcomet_core::domain::RepositoryRequirement;
use gitcomet_core::error::Error;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::finish::FinishOptions;
use gitcomet_core::git_flow::plan::{FlowFetch, FlowPlan, StartOptions};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;

/// What the user asks of Git Flow.
#[derive(Clone, Debug)]
pub enum GitFlowMsg {
    /// Create missing base branches, then write these settings.
    SaveSettings { repo_id: RepoId, config: FlowConfig },
    /// Fetch when asked, then read what an open dialog plans from.
    LoadFacts {
        repo_id: RepoId,
        request: FactsRequest,
        fetch: Option<FlowFetch>,
    },
    /// Run the plan the Start dialog showed, if the repository still agrees.
    Start {
        repo_id: RepoId,
        options: StartOptions,
        plan: FlowPlan,
    },
    /// Run the plan the Finish dialog showed, if the repository still agrees.
    Finish {
        repo_id: RepoId,
        options: FinishOptions,
        plan: FlowPlan,
    },
    /// Continue the finish paused in this worktree.
    Continue { repo_id: RepoId },
    /// Put back what the paused finish changed.
    Abort { repo_id: RepoId },
    /// Push again after a finish whose push alone failed.
    RetryPush { repo_id: RepoId },
    /// Delete paused-finish state that can't be read, putting nothing back.
    DiscardRecord { repo_id: RepoId },
}

impl GitFlowMsg {
    /// Git Flow branches are worked on in a working tree, so a bare
    /// repository is refused like other branch work.
    pub(crate) fn repository_requirement(&self) -> (RepoId, RepositoryRequirement) {
        match self {
            Self::SaveSettings { repo_id, .. }
            | Self::LoadFacts { repo_id, .. }
            | Self::Start { repo_id, .. }
            | Self::Finish { repo_id, .. }
            | Self::Continue { repo_id }
            | Self::Abort { repo_id }
            | Self::RetryPush { repo_id }
            | Self::DiscardRecord { repo_id } => (*repo_id, RepositoryRequirement::WorkingTree),
        }
    }
}

/// A Git Flow command as the command log and its completion know it.
/// `push_failed` is set by the run when every local step finished and only
/// the push failed; Retry push continues from there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitFlowCommandKind {
    SaveSettings {
        config: FlowConfig,
    },
    Start {
        options: StartOptions,
        plan: FlowPlan,
    },
    Finish {
        options: Box<FinishOptions>,
        plan: FlowPlan,
        push_failed: bool,
    },
    Continue {
        push_failed: bool,
    },
    Abort,
    RetryPush {
        push_failed: bool,
    },
    DiscardRecord,
}

impl GitFlowCommandKind {
    /// Head-dependent caches survive commands that leave HEAD alone.
    pub(crate) fn changes_head(&self) -> bool {
        match self {
            Self::SaveSettings { .. } | Self::DiscardRecord => false,
            Self::Start { .. }
            | Self::Finish { .. }
            | Self::Continue { .. }
            | Self::Abort
            | Self::RetryPush { .. } => true,
        }
    }

    /// Records that only the push failed, for the retry and the error.
    pub(crate) fn mark_push_failed(&mut self) {
        match self {
            Self::Finish { push_failed, .. }
            | Self::Continue { push_failed }
            | Self::RetryPush { push_failed } => *push_failed = true,
            Self::SaveSettings { .. } | Self::Start { .. } | Self::Abort | Self::DiscardRecord => {}
        }
    }

    pub fn push_failed(&self) -> bool {
        match self {
            Self::Finish { push_failed, .. }
            | Self::Continue { push_failed }
            | Self::RetryPush { push_failed } => *push_failed,
            Self::SaveSettings { .. } | Self::Start { .. } | Self::Abort | Self::DiscardRecord => {
                false
            }
        }
    }

    /// What runs again after a sign-in prompt: Continue once the engine has
    /// recorded progress, else the command itself. The push is the only step
    /// that signs in, and a failed push is recorded progress.
    pub(crate) fn retry_msg(self, repo_id: RepoId) -> Option<super::Msg> {
        let message = match self {
            Self::Finish {
                push_failed: true, ..
            }
            | Self::Continue { .. } => GitFlowMsg::Continue { repo_id },
            Self::Finish { options, plan, .. } => GitFlowMsg::Finish {
                repo_id,
                options: *options,
                plan,
            },
            Self::RetryPush { .. } => GitFlowMsg::RetryPush { repo_id },
            // Local only: nothing a sign-in could fix.
            Self::SaveSettings { .. } | Self::Start { .. } | Self::Abort | Self::DiscardRecord => {
                return None;
            }
        };
        Some(super::Msg::GitFlow(message))
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::SaveSettings { .. } => "Git Flow settings",
            Self::Start { .. } => "Git Flow start",
            // Read with " failed" after it in the error.
            Self::Finish {
                push_failed: true, ..
            }
            | Self::Continue { push_failed: true } => "Git Flow: Finished locally, but the push",
            Self::Finish { .. } => "Git Flow finish",
            Self::Continue { .. } => "Git Flow continue",
            Self::Abort => "Git Flow abort",
            Self::RetryPush { .. } => "Git Flow push",
            Self::DiscardRecord => "Git Flow discard",
        }
    }

    /// A finish lists the steps it ran, one per line.
    pub(crate) fn success_summary(&self) -> String {
        match self {
            Self::SaveSettings { .. } => "Git Flow settings: Saved".to_owned(),
            Self::Start { plan, .. } => format!("Git Flow: Started {}", plan.command.branch()),
            Self::Finish { plan, .. } => {
                let mut summary = format!("Git Flow: Finished {}", plan.command.branch());
                for step in &plan.steps {
                    summary.push_str("\n• ");
                    summary.push_str(&step.describe());
                }
                summary
            }
            Self::Continue { .. } => "Git Flow: Finish completed".to_owned(),
            Self::Abort => "Git Flow: Finish aborted".to_owned(),
            Self::RetryPush { .. } => "Git Flow: Pushed".to_owned(),
            Self::DiscardRecord => "Git Flow: Discarded the unreadable record".to_owned(),
        }
    }

    /// The command log's detail line.
    pub(crate) fn context(&self) -> String {
        match self {
            Self::SaveSettings { config } => config
                .bases
                .iter()
                .map(|base| base.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Start { plan, .. } | Self::Finish { plan, .. } => plan
                .steps
                .iter()
                .map(|step| step.describe())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Continue { .. } | Self::Abort | Self::RetryPush { .. } | Self::DiscardRecord => {
                String::new()
            }
        }
    }
}

#[derive(Clone, Debug, strum::IntoStaticStr)]
pub enum GitFlowEffect {
    Load {
        repo_id: RepoId,
    },
    /// Local reads only; the dialog's fetch already ran.
    LoadFacts {
        repo_id: RepoId,
        config: Box<FlowConfig>,
        request: FactsRequest,
    },
}

impl GitFlowEffect {
    pub(crate) fn repo_id(&self) -> RepoId {
        match self {
            Self::Load { repo_id } | Self::LoadFacts { repo_id, .. } => *repo_id,
        }
    }

    pub(crate) fn failed(self, error: Error) -> InternalMsg {
        match self {
            Self::Load { repo_id } => InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
                repo_id,
                result: Err(error),
            }),
            Self::LoadFacts {
                repo_id, request, ..
            } => InternalMsg::GitFlow(GitFlowInternalMsg::FactsLoaded {
                repo_id,
                request,
                result: Err(error),
            }),
        }
    }
}

#[derive(Debug, strum::IntoStaticStr)]
pub enum GitFlowInternalMsg {
    Loaded {
        repo_id: RepoId,
        result: Result<GitFlowSnapshot, Error>,
    },
    FactsLoaded {
        repo_id: RepoId,
        request: FactsRequest,
        result: Result<FlowFacts, Error>,
    },
}
