use super::InternalMsg;
use crate::model::RepoId;
use gitcomet_core::domain::RepositoryRequirement;
use gitcomet_core::error::Error;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::finish::FinishOptions;
use gitcomet_core::git_flow::integrate::IntegrateOptions;
use gitcomet_core::git_flow::plan::{FlowFetch, FlowPlan, FlowStep, StartOptions, WorktreeCleanup};
use gitcomet_core::git_flow::preflight::{FlowCheck, FlowPrediction};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::git_flow::undo::FinishUndo;
use gitcomet_core::git_flow::update::UpdateOptions;
use gitcomet_core::services::{CancellationToken, CommandOutput};
use std::path::PathBuf;
use std::sync::Arc;

/// What the user asks of Git Flow.
#[derive(Clone, Debug)]
pub enum GitFlowMsg {
    /// Create missing base branches, then write these settings.
    SaveSettings {
        repo_id: RepoId,
        config: FlowConfig,
    },
    /// Copy the shared keys of `.gitflow` into the clone's config, and its
    /// paths only when `trust`.
    UseSharedSettings {
        repo_id: RepoId,
        trust: bool,
    },
    /// Write the clone's shared keys to `.gitflow`.
    SaveSharedFile {
        repo_id: RepoId,
    },
    /// Fetch when asked, then read what an open dialog plans from.
    LoadFacts {
        repo_id: RepoId,
        request: FactsRequest,
        fetch: Option<FlowFetch>,
    },
    ChangeStartPoint {
        repo_id: RepoId,
        request: FactsRequest,
    },
    CheckPlan {
        repo_id: RepoId,
        revision: u64,
        checks: Arc<[FlowCheck]>,
    },
    CancelCheck {
        repo_id: RepoId,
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
    /// Run the plan the Update dialog showed, if the repository still agrees.
    Update {
        repo_id: RepoId,
        options: UpdateOptions,
        plan: FlowPlan,
    },
    /// Run the plan the Integrate dialog showed, if the repository still
    /// agrees.
    Integrate {
        repo_id: RepoId,
        options: IntegrateOptions,
        plan: FlowPlan,
    },
    /// Continue the command paused in this worktree.
    Continue {
        repo_id: RepoId,
    },
    /// Put back what the paused command changed.
    Abort {
        repo_id: RepoId,
    },
    /// Push again after a finish or integrate whose push alone failed.
    RetryPush {
        repo_id: RepoId,
    },
    /// Delete paused-command state that can't be read, putting nothing back.
    DiscardRecord {
        repo_id: RepoId,
    },
    /// Put back what the last finish in this worktree changed.
    Undo {
        repo_id: RepoId,
    },
}

impl GitFlowMsg {
    /// Git Flow branches are worked on in a working tree, so a bare
    /// repository is refused like other branch work.
    pub(crate) fn repository_requirement(&self) -> (RepoId, RepositoryRequirement) {
        match self {
            Self::SaveSettings { repo_id, .. }
            | Self::UseSharedSettings { repo_id, .. }
            | Self::SaveSharedFile { repo_id }
            | Self::LoadFacts { repo_id, .. }
            | Self::ChangeStartPoint { repo_id, .. }
            | Self::CheckPlan { repo_id, .. }
            | Self::CancelCheck { repo_id }
            | Self::Start { repo_id, .. }
            | Self::Finish { repo_id, .. }
            | Self::Update { repo_id, .. }
            | Self::Integrate { repo_id, .. }
            | Self::Continue { repo_id }
            | Self::Abort { repo_id }
            | Self::RetryPush { repo_id }
            | Self::DiscardRecord { repo_id }
            | Self::Undo { repo_id } => (*repo_id, RepositoryRequirement::WorkingTree),
        }
    }
}

/// A Git Flow command as the command log and its completion know it.
/// `finished_locally` is set by the run when every local step finished and
/// only the push failed, holding what the local steps printed; Retry push
/// continues from there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitFlowCommandKind {
    SaveSettings {
        config: FlowConfig,
    },
    UseSharedSettings {
        trust: bool,
    },
    SaveSharedFile,
    Start {
        options: StartOptions,
        plan: FlowPlan,
    },
    Finish {
        recorded: bool,
        options: Box<FinishOptions>,
        plan: FlowPlan,
        finished_locally: Option<Box<CommandOutput>>,
    },
    Update {
        recorded: bool,
        options: UpdateOptions,
        plan: FlowPlan,
    },
    Integrate {
        recorded: bool,
        options: IntegrateOptions,
        plan: FlowPlan,
        finished_locally: Option<Box<CommandOutput>>,
    },
    Continue {
        finished_locally: Option<Box<CommandOutput>>,
        worktree_cleanup: Option<WorktreeCleanup>,
    },
    Abort,
    RetryPush {
        finished_locally: Option<Box<CommandOutput>>,
    },
    DiscardRecord,
    Undo,
}

impl GitFlowCommandKind {
    /// Head-dependent caches survive commands that leave HEAD alone.
    pub(crate) fn changes_head(&self) -> bool {
        match self {
            Self::SaveSettings { .. }
            | Self::UseSharedSettings { .. }
            | Self::SaveSharedFile
            | Self::DiscardRecord => false,
            Self::Start { .. }
            | Self::Finish { .. }
            | Self::Update { .. }
            | Self::Integrate { .. }
            | Self::Continue { .. }
            | Self::Abort
            | Self::RetryPush { .. }
            | Self::Undo => true,
        }
    }

    /// The worktree a start made, which opens as a tab once it succeeds.
    pub(crate) fn opens_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::Start { plan, .. } => plan.steps.iter().find_map(FlowStep::new_worktree),
            _ => None,
        }
    }

    pub(crate) fn opens_worktree_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::Start { plan, .. } => plan.steps.iter_mut().find_map(FlowStep::new_worktree_mut),
            _ => None,
        }
    }

    pub(crate) fn worktree_cleanup(&self) -> Option<WorktreeCleanup> {
        match self {
            Self::Finish { plan, .. } => plan.steps.iter().find_map(FlowStep::worktree_cleanup),
            Self::Continue {
                worktree_cleanup, ..
            } => worktree_cleanup.clone(),
            _ => None,
        }
    }

    /// Records that only the push failed, with the local steps' output, for
    /// the retry and the command log.
    pub(crate) fn mark_push_failed(&mut self, local: CommandOutput) {
        match self {
            Self::Finish {
                finished_locally, ..
            }
            | Self::Integrate {
                finished_locally, ..
            }
            | Self::Continue {
                finished_locally, ..
            }
            | Self::RetryPush { finished_locally } => *finished_locally = Some(Box::new(local)),
            Self::SaveSettings { .. }
            | Self::UseSharedSettings { .. }
            | Self::SaveSharedFile
            | Self::Start { .. }
            | Self::Update { .. }
            | Self::Abort
            | Self::DiscardRecord
            | Self::Undo => {}
        }
    }

    /// What the local steps printed, when they all finished and only the push
    /// failed.
    pub fn finished_locally(&self) -> Option<&CommandOutput> {
        match self {
            Self::Finish {
                finished_locally, ..
            }
            | Self::Integrate {
                finished_locally, ..
            }
            | Self::Continue {
                finished_locally, ..
            }
            | Self::RetryPush { finished_locally } => finished_locally.as_deref(),
            Self::SaveSettings { .. }
            | Self::UseSharedSettings { .. }
            | Self::SaveSharedFile
            | Self::Start { .. }
            | Self::Update { .. }
            | Self::Abort
            | Self::DiscardRecord
            | Self::Undo => None,
        }
    }

    pub fn push_failed(&self) -> bool {
        self.finished_locally().is_some()
    }

    /// A finish whose success leaves something Undo can reverse.
    pub(crate) fn offers_undo(&self) -> bool {
        matches!(self, Self::Finish { plan, .. } if FinishUndo::offered_after(plan))
    }

    pub(crate) fn mark_recorded(&mut self) {
        match self {
            Self::Finish { recorded, .. }
            | Self::Update { recorded, .. }
            | Self::Integrate { recorded, .. } => *recorded = true,
            _ => {}
        }
    }

    /// Continue after the engine has recorded progress, else retry the original command.
    pub(crate) fn retry_msg(self, repo_id: RepoId) -> Option<super::Msg> {
        let message = match self {
            Self::Finish {
                finished_locally: Some(_),
                ..
            }
            | Self::Integrate {
                finished_locally: Some(_),
                ..
            }
            | Self::Finish { recorded: true, .. }
            | Self::Integrate { recorded: true, .. }
            | Self::Update { recorded: true, .. }
            | Self::Continue { .. } => GitFlowMsg::Continue { repo_id },
            Self::Finish { options, plan, .. } => GitFlowMsg::Finish {
                repo_id,
                options: *options,
                plan,
            },
            Self::Integrate { options, plan, .. } => GitFlowMsg::Integrate {
                repo_id,
                options,
                plan,
            },
            Self::RetryPush { .. } => GitFlowMsg::RetryPush { repo_id },
            // Local only: nothing a sign-in could fix.
            Self::SaveSettings { .. }
            | Self::UseSharedSettings { .. }
            | Self::SaveSharedFile
            | Self::Start { .. }
            | Self::Update { .. }
            | Self::Abort
            | Self::DiscardRecord
            | Self::Undo => {
                return None;
            }
        };
        Some(super::Msg::GitFlow(message))
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::SaveSettings { .. } => "Git Flow settings",
            Self::UseSharedSettings { .. } => "Git Flow team settings",
            Self::SaveSharedFile => "Git Flow save to .gitflow",
            Self::Start { .. } => "Git Flow start",
            // Read with " failed" after it in the error.
            Self::Finish {
                finished_locally: Some(_),
                ..
            } => "Git Flow: Finished locally, but the push",
            Self::Integrate {
                finished_locally: Some(_),
                ..
            } => "Git Flow: Integrated locally, but the push",
            Self::Continue {
                finished_locally: Some(_),
                ..
            } => "Git Flow: Done locally, but the push",
            Self::Finish { .. } => "Git Flow finish",
            Self::Update { .. } => "Git Flow update",
            Self::Integrate { .. } => "Git Flow integrate",
            Self::Continue { .. } => "Git Flow continue",
            Self::Abort => "Git Flow abort",
            Self::RetryPush { .. } => "Git Flow push",
            Self::DiscardRecord => "Git Flow discard",
            Self::Undo => "Git Flow undo",
        }
    }

    /// A finish, update or integrate lists the steps it ran, one per line.
    pub(crate) fn success_summary(&self) -> String {
        let with_steps = |done: String, plan: &FlowPlan| {
            let mut summary = done;
            for step in &plan.steps {
                summary.push_str("\n• ");
                summary.push_str(&step.describe());
            }
            summary
        };
        match self {
            Self::SaveSettings { .. } => "Git Flow settings: Saved".to_owned(),
            Self::UseSharedSettings { .. } => "Git Flow: Using the team's settings".to_owned(),
            Self::SaveSharedFile => "Git Flow: Saved the settings to .gitflow".to_owned(),
            Self::Start { plan, .. } => format!("Git Flow: Started {}", plan.command.branch()),
            Self::Finish { plan, .. } => with_steps(
                format!("Git Flow: Finished {}", plan.command.branch()),
                plan,
            ),
            Self::Update { plan, .. } => {
                with_steps(format!("Git Flow: Updated {}", plan.command.branch()), plan)
            }
            Self::Integrate { plan, .. } => with_steps(
                format!("Git Flow: Integrated {}", plan.command.branch()),
                plan,
            ),
            Self::Continue { .. } => "Git Flow: Continued and completed".to_owned(),
            Self::Abort => "Git Flow: Aborted".to_owned(),
            Self::RetryPush { .. } => "Git Flow: Pushed".to_owned(),
            Self::DiscardRecord => "Git Flow: Discarded the unreadable record".to_owned(),
            Self::Undo => "Git Flow: Undid the finish".to_owned(),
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
            Self::Start { plan, .. }
            | Self::Finish { plan, .. }
            | Self::Update { plan, .. }
            | Self::Integrate { plan, .. } => plan
                .steps
                .iter()
                .map(|step| step.describe())
                .collect::<Vec<_>>()
                .join(", "),
            Self::UseSharedSettings { .. }
            | Self::SaveSharedFile
            | Self::Continue { .. }
            | Self::Abort
            | Self::RetryPush { .. }
            | Self::DiscardRecord
            | Self::Undo => String::new(),
        }
    }
}

#[derive(Clone, Debug, strum::IntoStaticStr)]
pub enum GitFlowEffect {
    Load {
        repo_id: RepoId,
    },
    /// Local reads only.
    LoadFacts {
        repo_id: RepoId,
        cancellation: CancellationToken,
        revision: u64,
        config: Box<FlowConfig>,
        request: FactsRequest,
        /// Read while the dialog's fetch runs, so the dialog shows its form
        /// meanwhile; the read after the fetch replaces it.
        preliminary: bool,
    },
    CheckPlan {
        repo_id: RepoId,
        revision: u64,
        checks: Arc<[FlowCheck]>,
        cancellation: CancellationToken,
    },
}

impl GitFlowEffect {
    pub(crate) fn repo_id(&self) -> RepoId {
        match self {
            Self::Load { repo_id }
            | Self::LoadFacts { repo_id, .. }
            | Self::CheckPlan { repo_id, .. } => *repo_id,
        }
    }

    pub(crate) fn failed(self, error: Error) -> InternalMsg {
        match self {
            Self::Load { repo_id } => InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
                repo_id,
                result: Err(error),
            }),
            Self::LoadFacts {
                repo_id,
                revision,
                request,
                preliminary,
                ..
            } => InternalMsg::GitFlow(GitFlowInternalMsg::FactsLoaded {
                repo_id,
                revision,
                request,
                result: Err(error),
                preliminary,
            }),
            Self::CheckPlan {
                repo_id, revision, ..
            } => InternalMsg::GitFlow(GitFlowInternalMsg::PlanChecked {
                repo_id,
                revision,
                result: Err(error),
            }),
        }
    }
}

#[derive(Debug, strum::IntoStaticStr)]
pub enum GitFlowInternalMsg {
    Loaded {
        repo_id: RepoId,
        result: Result<Box<GitFlowSnapshot>, Error>,
    },
    FactsLoaded {
        repo_id: RepoId,
        revision: u64,
        request: FactsRequest,
        result: Result<Arc<FlowFacts>, Error>,
        preliminary: bool,
    },
    PlanChecked {
        repo_id: RepoId,
        revision: u64,
        result: Result<Arc<[FlowPrediction]>, Error>,
    },
}
