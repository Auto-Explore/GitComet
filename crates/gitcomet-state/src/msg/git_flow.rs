use super::InternalMsg;
use crate::model::RepoId;
use gitcomet_core::domain::RepositoryRequirement;
use gitcomet_core::error::Error;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;

/// What the user asks of Git Flow.
#[derive(Clone, Debug)]
pub enum GitFlowMsg {
    /// Create missing base branches, then write these settings.
    SaveSettings { repo_id: RepoId, config: FlowConfig },
}

impl GitFlowMsg {
    /// Git Flow branches are worked on in a working tree, so a bare
    /// repository is refused like other branch work.
    pub(crate) fn repository_requirement(&self) -> (RepoId, RepositoryRequirement) {
        match self {
            Self::SaveSettings { repo_id, .. } => (*repo_id, RepositoryRequirement::WorkingTree),
        }
    }
}

/// A Git Flow command as the command log and its completion know it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitFlowCommandKind {
    SaveSettings { config: FlowConfig },
}

impl GitFlowCommandKind {
    /// Head-dependent caches survive commands that leave HEAD alone.
    pub(crate) fn changes_head(&self) -> bool {
        match self {
            Self::SaveSettings { .. } => false,
        }
    }

    pub(crate) fn writes_worktree(&self) -> bool {
        match self {
            Self::SaveSettings { .. } => false,
        }
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::SaveSettings { .. } => "Git Flow settings",
        }
    }

    pub(crate) fn success_summary(&self) -> String {
        match self {
            Self::SaveSettings { .. } => "Git Flow settings: Saved".to_owned(),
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
        }
    }
}

#[derive(Clone, Debug, strum::IntoStaticStr)]
pub enum GitFlowEffect {
    Load { repo_id: RepoId },
}

impl GitFlowEffect {
    pub(crate) fn repo_id(&self) -> RepoId {
        match self {
            Self::Load { repo_id } => *repo_id,
        }
    }

    pub(crate) fn failed(self, error: Error) -> InternalMsg {
        match self {
            Self::Load { repo_id } => InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
                repo_id,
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
}
