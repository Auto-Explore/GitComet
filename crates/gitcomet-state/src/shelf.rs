//! The shelf's list, the open entry's file preview, and the messages that
//! shelve, restore and delete entries. See `gitcomet_core::shelf`.

use crate::model::{Loadable, RepoId};
use crate::msg::{InternalMsg, Msg, RepoActionKind};
use gitcomet_core::domain::RepositoryRequirement;
use gitcomet_core::error::Error;
use gitcomet_core::shelf::{ShelfEntry, ShelfId, ShelfRequest};
use std::path::PathBuf;
use std::sync::Arc;

/// One repository's shelf, shared by its linked worktrees on disk.
#[derive(Clone, Debug)]
pub struct ShelfState {
    pub entries: Loadable<Arc<Vec<ShelfEntry>>>,
    /// Bumped whenever `entries` or `preview` changes.
    pub rev: u64,
    /// The newest list request; older replies are dropped.
    pub(crate) request: u64,
    pub preview: Option<ShelfPreview>,
}

impl Default for ShelfState {
    fn default() -> Self {
        Self {
            entries: Loadable::NotLoaded,
            rev: 0,
            request: 0,
            preview: None,
        }
    }
}

impl ShelfState {
    pub fn entry(&self, id: &ShelfId) -> Option<&ShelfEntry> {
        match &self.entries {
            Loadable::Ready(entries) => entries.iter().find(|entry| entry.id == *id),
            _ => None,
        }
    }

    /// Forgets the list so the next sidebar pass loads it again.
    pub(crate) fn reset(&mut self) {
        self.entries = Loadable::NotLoaded;
        self.preview = None;
        self.request = self.request.wrapping_add(1);
        self.rev = self.rev.wrapping_add(1);
    }

    pub(crate) fn begin_load(&mut self) -> u64 {
        self.request = self.request.wrapping_add(1);
        if !matches!(self.entries, Loadable::Ready(_)) {
            self.entries = Loadable::Loading;
        }
        self.rev = self.rev.wrapping_add(1);
        self.request
    }
}

/// One shelved file's stored patch, shown read-only.
#[derive(Clone, Debug)]
pub struct ShelfPreview {
    pub id: ShelfId,
    pub path: PathBuf,
    pub patch: Loadable<Arc<str>>,
    pub(crate) request: u64,
}

#[derive(Clone, Debug)]
pub enum ShelfMsg {
    Load {
        repo_id: RepoId,
    },
    Shelve {
        repo_id: RepoId,
        request: ShelfRequest,
    },
    /// Restore the entry, or only `paths` of it. `keep` leaves it on the shelf.
    Unshelve {
        repo_id: RepoId,
        id: ShelfId,
        paths: Option<Vec<PathBuf>>,
        keep: bool,
    },
    Delete {
        repo_id: RepoId,
        id: ShelfId,
    },
    Preview {
        repo_id: RepoId,
        id: ShelfId,
        path: PathBuf,
    },
    ClosePreview {
        repo_id: RepoId,
    },
}

impl ShelfMsg {
    pub fn repo_id(&self) -> RepoId {
        match self {
            Self::Load { repo_id }
            | Self::Shelve { repo_id, .. }
            | Self::Unshelve { repo_id, .. }
            | Self::Delete { repo_id, .. }
            | Self::Preview { repo_id, .. }
            | Self::ClosePreview { repo_id } => *repo_id,
        }
    }

    pub fn repository_requirement(&self) -> RepositoryRequirement {
        match self {
            Self::Shelve { .. } | Self::Unshelve { .. } => RepositoryRequirement::WorkingTree,
            Self::Load { .. }
            | Self::Delete { .. }
            | Self::Preview { .. }
            | Self::ClosePreview { .. } => RepositoryRequirement::Repository,
        }
    }

    /// Whether the message runs Git or touches the shelf on disk.
    pub(crate) fn runs_git(&self) -> bool {
        !matches!(self, Self::ClosePreview { .. })
    }
}

#[derive(Clone, Debug)]
pub enum ShelfEffect {
    Load {
        repo_id: RepoId,
        request: u64,
    },
    Patch {
        repo_id: RepoId,
        request: u64,
        id: ShelfId,
        path: PathBuf,
    },
    Shelve {
        repo_id: RepoId,
        request: ShelfRequest,
    },
    Unshelve {
        repo_id: RepoId,
        id: ShelfId,
        paths: Option<Vec<PathBuf>>,
        keep: bool,
    },
    Delete {
        repo_id: RepoId,
        id: ShelfId,
    },
}

impl ShelfEffect {
    pub(crate) fn repo_id(&self) -> RepoId {
        match self {
            Self::Load { repo_id, .. }
            | Self::Patch { repo_id, .. }
            | Self::Shelve { repo_id, .. }
            | Self::Unshelve { repo_id, .. }
            | Self::Delete { repo_id, .. } => *repo_id,
        }
    }

    /// The repo action a command runs as; loads are not actions.
    pub(crate) fn action(&self) -> Option<RepoActionKind> {
        match self {
            Self::Shelve { .. } => Some(RepoActionKind::Shelve),
            Self::Unshelve { .. } => Some(RepoActionKind::Unshelve),
            Self::Delete { .. } => Some(RepoActionKind::DeleteShelf),
            Self::Load { .. } | Self::Patch { .. } => None,
        }
    }
}

/// The completion an effect sends when Git cannot run at all.
pub(crate) fn unavailable(effect: ShelfEffect, error: Error) -> Msg {
    let repo_id = effect.repo_id();
    Msg::Internal(match effect {
        ShelfEffect::Load { request, .. } => InternalMsg::ShelfLoaded {
            repo_id,
            request,
            result: Err(error),
        },
        ShelfEffect::Patch { request, .. } => InternalMsg::ShelfPatchLoaded {
            repo_id,
            request,
            result: Err(error),
        },
        ShelfEffect::Shelve { .. } | ShelfEffect::Unshelve { .. } | ShelfEffect::Delete { .. } => {
            InternalMsg::RepoActionFinished {
                repo_id,
                action: effect.action().unwrap_or(RepoActionKind::Shelve),
                result: Err(error),
            }
        }
    })
}
