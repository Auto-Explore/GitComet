use super::Msg;
use crate::model::{RepoId, RepoTabMode};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepoTabSource {
    Standalone(RepoId),
    Group(RepoId),
    Worktree(RepoId),
}

impl RepoTabSource {
    pub fn repo_id(self) -> RepoId {
        match self {
            Self::Standalone(id) | Self::Group(id) | Self::Worktree(id) => id,
        }
    }

    pub fn reorder_before(self, insert_before: Option<RepoId>) -> Msg {
        Msg::RepoTabs(RepoTabsMsg::Reorder {
            source: self,
            insert_before,
        })
    }
}

#[derive(Debug)]
pub enum RepoTabsMsg {
    SetMode(RepoTabMode),
    Reorder {
        source: RepoTabSource,
        insert_before: Option<RepoId>,
    },
}

impl RepoTabsMsg {
    pub(crate) fn repo_id(&self) -> Option<RepoId> {
        match self {
            Self::SetMode(_) => None,
            Self::Reorder { source, .. } => Some(source.repo_id()),
        }
    }
}
