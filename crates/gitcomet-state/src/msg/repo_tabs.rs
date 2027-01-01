use super::Msg;
use crate::model::{RepoId, RepoLifetime, RepoTabMode};
use gitcomet_core::error::Error;
use gitcomet_core::services::RepositoryTabSnapshot;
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

/// A tab for the sweep to read, with what identifies its answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoTabRead {
    pub lifetime: RepoLifetime,
    pub workdir: PathBuf,
    /// The tab's `upstream_divergence_rev` when the read was handed out. A
    /// tab that loaded its own tracking since has the newer answer.
    pub tracking_rev: u64,
}

#[derive(Debug)]
pub struct RepoTabTracking {
    pub read: RepoTabRead,
    pub snapshot: Result<RepositoryTabSnapshot, Error>,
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
    /// The window is in use again: nothing watches the tabs that do not
    /// read their own tracking, so read each one's folder and branch again.
    Recheck,
    Reorder {
        source: RepoTabSource,
        insert_before: Option<RepoId>,
    },
}

impl RepoTabsMsg {
    pub(crate) fn repo_id(&self) -> Option<RepoId> {
        match self {
            Self::SetMode(_) | Self::Locations(_) | Self::Recheck => None,
            Self::Reorder { source, .. } => Some(source.repo_id()),
        }
    }
}
