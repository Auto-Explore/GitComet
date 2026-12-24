//! Filesystem operations shared by all windows. This service never stages Git
//! changes. Call it on a worker; saves and journal operations share its lock.
mod engine;
mod io;
mod storage;
#[cfg(any(not(any(windows, target_os = "macos")), all(test, unix)))]
mod trash;

pub use engine::{
    Filesystem, cleanup_on_shutdown, configure_journal_storage, global,
    sweep_leaked_journal_storage,
};
pub use io::{
    DiskVersion, absolute_identity, open_regular_file, open_regular_read_source,
    read_worktree_file_if_present, validate_name,
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
pub use storage::same_volume;

/// Identity of a live filesystem document, independent of repository tabs.
/// Revision previews retain their separate Git revision identities.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct DocumentIdentity(pub PathBuf);

impl DocumentIdentity {
    pub fn resolve(path: &std::path::Path) -> std::io::Result<Self> {
        absolute_identity(path).map(Self)
    }

    pub fn retarget(&self, changes: &[PathChange]) -> Self {
        let mut path = self.0.clone();
        for change in changes {
            if let Some(next) = change.retarget(&path) {
                path = next;
            }
        }
        Self(path)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct OperationId(pub u64);

impl OperationId {
    pub fn allocate() -> Self {
        Self(gitcomet_base::next_operation_id())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransferIntent {
    Copy,
    Move,
}

#[derive(Clone, Debug)]
pub enum MergeOutput {
    Write(Arc<[u8]>),
    Delete,
}

#[derive(Clone, Debug)]
pub enum Operation {
    CompleteOutbound {
        receipt: OutboundReceipt,
        intent: Option<TransferIntent>,
        source_removed: bool,
    },
    Save {
        path: PathBuf,
        /// Repository editor saves must stay under this worktree without
        /// traversing symlinks. Standalone documents have no worktree boundary.
        worktree: Option<PathBuf>,
        contents: Arc<[u8]>,
        expected: Option<DiskVersion>,
        overwrite: bool,
    },
    ResolveConflict {
        path: PathBuf,
        worktree: PathBuf,
        output: MergeOutput,
        expected: Option<DiskVersion>,
    },
    CreateFile {
        path: PathBuf,
    },
    CreateDirectory {
        path: PathBuf,
    },
    Transfer {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        intent: TransferIntent,
    },
    Duplicate {
        sources: Vec<PathBuf>,
    },
    Rename {
        source: PathBuf,
        name: OsString,
    },
    Trash {
        sources: Vec<PathBuf>,
    },
    TrashWorktreeFiles {
        worktree: PathBuf,
        sources: Vec<PathBuf>,
    },
    DeletePermanently {
        sources: Vec<PathBuf>,
        confirmed: bool,
    },
    Undo,
    Redo,
}

impl Operation {
    pub fn sources(&self) -> &[PathBuf] {
        match self {
            Self::ResolveConflict {
                path,
                output: MergeOutput::Delete,
                ..
            } => std::slice::from_ref(path),
            Self::Transfer { sources, .. }
            | Self::Duplicate { sources }
            | Self::Trash { sources }
            | Self::TrashWorktreeFiles { sources, .. }
            | Self::DeletePermanently { sources, .. } => sources,
            Self::CompleteOutbound { receipt, .. } => &receipt.paths,
            Self::Rename { source, .. } => std::slice::from_ref(source),
            _ => &[],
        }
    }

    pub fn removes_sources(&self) -> bool {
        matches!(
            self,
            Self::Trash { .. }
                | Self::TrashWorktreeFiles { .. }
                | Self::ResolveConflict {
                    output: MergeOutput::Delete,
                    ..
                }
                | Self::DeletePermanently { .. }
                | Self::CompleteOutbound {
                    intent: Some(TransferIntent::Move),
                    source_removed: false,
                    ..
                }
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictChoice {
    KeepBoth,
    Replace,
    Merge,
    Skip,
    Cancel,
}

/// A decision applies only to the object that was shown in the prompt.
#[derive(Clone, Debug)]
pub struct ConflictResolution {
    pub expected: DiskVersion,
    pub choice: ConflictChoice,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub id: OperationId,
    pub logical_id: OperationId,
    pub operation: Operation,
    pub resolutions: BTreeMap<PathBuf, ConflictResolution>,
    pub cancellation: Cancellation,
    /// A native sender owns removal after this copy succeeds. The resulting
    /// transfer is completed by that application and is outside our journal.
    pub native_source_move: bool,
}

impl Request {
    pub fn new(operation: Operation) -> Self {
        Self::with_id(OperationId::allocate(), operation)
    }

    pub fn with_id(id: OperationId, operation: Operation) -> Self {
        Self {
            id,
            logical_id: id,
            operation,
            resolutions: BTreeMap::new(),
            cancellation: Cancellation::default(),
            native_source_move: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub version: DiskVersion,
    pub can_merge: bool,
    /// Resume the enclosing directory merge after resolving a child collision.
    pub continuation: Option<Box<Request>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PathChange {
    pub old: Option<PathBuf>,
    pub new: Option<PathBuf>,
}

impl PathChange {
    pub fn retarget(&self, path: &std::path::Path) -> Option<PathBuf> {
        let new = self.new.as_ref()?;
        let suffix = path.strip_prefix(self.old.as_ref()?).ok()?;
        Some(if suffix.as_os_str().is_empty() {
            new.clone()
        } else {
            new.join(suffix)
        })
    }
}

#[derive(Clone, Debug)]
pub enum ItemOutcome {
    Completed,
    Skipped,
    Cancelled,
    Conflict(Conflict),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct ItemResult {
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub outcome: ItemOutcome,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub id: OperationId,
    pub completed_items: usize,
    pub total_items: usize,
    pub current_path: PathBuf,
}

/// The undo journal entry a result's changes belong to, named by its logical operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JournalMove {
    /// The operation, or a redo of it, made the changes.
    Applied(OperationId),
    /// An undo reversed them.
    Undone(OperationId),
}

impl JournalMove {
    pub fn inverse(self) -> Self {
        match self {
            Self::Applied(id) => Self::Undone(id),
            Self::Undone(id) => Self::Applied(id),
        }
    }
}

#[derive(Clone, Debug)]
pub struct OperationResult {
    pub saved_version: Option<DiskVersion>,
    /// Disk identities captured while the operation still owns the filesystem
    /// lock. Editors adopt these only when their saved contents still match.
    pub moved_versions: BTreeMap<PathBuf, DiskVersion>,
    pub id: OperationId,
    pub items: Vec<ItemResult>,
    pub changes: Vec<PathChange>,
    /// `None` when the changes entered no journal entry, so nothing can undo them.
    pub journal: Option<JournalMove>,
    pub undo_available: bool,
    pub redo_available: bool,
}

impl OperationResult {
    pub fn succeeded(&self) -> bool {
        self.items
            .iter()
            .all(|item| matches!(item.outcome, ItemOutcome::Completed | ItemOutcome::Skipped))
    }
}

/// Saved-disk snapshot taken before offering items to another application.
#[derive(Clone, Debug)]
pub struct OutboundReceipt {
    pub id: OperationId,
    pub paths: Vec<PathBuf>,
    pub directories: Vec<bool>,
    pub(crate) versions: Vec<DiskVersion>,
}
