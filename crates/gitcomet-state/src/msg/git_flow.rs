use super::InternalMsg;
use crate::model::RepoId;
use gitcomet_core::error::Error;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;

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
