use super::Msg;
use crate::model::{RepoId, RepoLifetime, RepoTabMode};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct RepoTabLocation {
    pub lifetime: RepoLifetime,
    pub workdir: PathBuf,
    pub superprojects: Option<Arc<[PathBuf]>>,
    pub common_dir: Option<Arc<Path>>,
    pub branch: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepoTabSource {
    Standalone(RepoId),
    Group(RepoId),
    Worktree(RepoId),
    Submodule { repo_id: RepoId, parent_id: RepoId },
}

impl RepoTabSource {
    pub fn repo_id(self) -> RepoId {
        match self {
            Self::Standalone(id) | Self::Group(id) | Self::Worktree(id) => id,
            Self::Submodule { repo_id, .. } => repo_id,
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
    Locations(Vec<RepoTabLocation>),
    Reorder {
        source: RepoTabSource,
        insert_before: Option<RepoId>,
    },
}

impl RepoTabsMsg {
    pub(crate) fn repo_id(&self) -> Option<RepoId> {
        match self {
            Self::SetMode(_) | Self::Locations(_) => None,
            Self::Reorder { source, .. } => Some(source.repo_id()),
        }
    }
}
