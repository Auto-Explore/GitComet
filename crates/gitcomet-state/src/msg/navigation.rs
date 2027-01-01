use super::Msg;
use crate::model::{NavInputId, NavRequestId, NavigationTarget, RepoId};
use gitcomet_core::services::CancellationToken;

#[derive(Clone, Debug)]
pub enum NavigationMsg {
    Restore {
        request: NavRequestId,
        repo_id: RepoId,
        lifetime: u64,
        target: NavigationTarget,
        /// The window's last visible file, used when a stream visit opens in single-file mode.
        stream_file: Option<Box<gitcomet_core::domain::DiffTarget>>,
        cancellation: CancellationToken,
    },
    /// Retire the restore and roll back if its origin is still eligible.
    Cancel {
        request: NavRequestId,
        origin: Option<(RepoId, u64, NavigationTarget)>,
    },
    /// Publish this request and the visit sequence through which its messages ran.
    Acknowledge { request: NavRequestId },
    /// Order a window input against store visits without changing the active tab.
    WindowInput {
        input: NavInputId,
        repo_id: RepoId,
        lifetime: u64,
    },
    /// Record a window-owned place in its repository, retaining its History selection.
    WindowVisit {
        input: NavInputId,
        repo_id: RepoId,
        lifetime: u64,
    },
}

impl NavigationMsg {
    pub(super) fn repo_id(&self) -> Option<RepoId> {
        match self {
            Self::Restore { repo_id, .. }
            | Self::WindowInput { repo_id, .. }
            | Self::WindowVisit { repo_id, .. } => Some(*repo_id),
            Self::Cancel { origin, .. } => origin.map(|(repo_id, _, _)| repo_id),
            Self::Acknowledge { .. } => None,
        }
    }
}

impl From<NavigationMsg> for Msg {
    fn from(message: NavigationMsg) -> Self {
        Self::Navigation(message)
    }
}
