mod class;
mod conflict_plan_origin;
mod conflict_region_origin;
mod control;
mod effect;
mod git_flow;
mod message;
mod message_debug;
mod navigation;
mod persistence;
mod references;
mod repo_command;
mod repo_command_kind;
mod repo_external_change;
mod repo_path;
mod repo_path_list;
mod repo_tabs;
mod repository_requirement;
mod stage;
mod status;
mod store_event;

#[derive(Clone, Debug)]
pub enum FileHistoryAction {
    Open {
        path: std::path::PathBuf,
        limit: usize,
        opening: gitcomet_core::services::CancellationToken,
    },
    Close {
        opening: gitcomet_core::services::CancellationToken,
    },
}

/// Bind a tag push and any authenticated retry to the opening that the
/// caller confirmed. An in-place conversion can reuse the same tab ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagPushCommand {
    pub opening: crate::model::RepoLifetime,
    pub request: gitcomet_core::tag_push::TagPushRequest,
}

/// A mutation of a selected stash, after any required confirmation.
#[derive(Clone, Debug)]
pub enum StashAction {
    Apply,
    Pop,
    Drop,
    Branch(String),
}

impl StashAction {
    pub fn message(self, repo_id: crate::model::RepoId, stash: crate::model::StashTarget) -> Msg {
        match self {
            Self::Apply => Msg::ApplyStash { repo_id, stash },
            Self::Pop => Msg::PopStash { repo_id, stash },
            Self::Drop => Msg::DropStash { repo_id, stash },
            Self::Branch(name) => Msg::StashBranch {
                repo_id,
                stash,
                name,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub enum StashSubmission {
    All {
        message: String,
        include_untracked: bool,
    },
    Selected {
        lifetime: u64,
        request: std::sync::Arc<gitcomet_core::stash::StashRequest>,
        completion: smol::channel::Sender<
            gitcomet_core::services::Result<gitcomet_core::stash::StashOutcome>,
        >,
    },
}

pub(crate) use class::ViewNavigation;
pub use conflict_plan_origin::ConflictPlanOrigin;
pub use conflict_region_origin::ConflictRegionOrigin;
pub use control::ControlEffect;
pub use effect::{Effect, FileHistoryPageRequest};
pub use git_flow::{GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg};
pub use navigation::NavigationMsg;
pub use persistence::PersistenceEffect;
pub use references::ReferenceEffect;
pub use repo_command::{GitFlowRun, RepoCommandEffect, WorktreeRemoval};
pub use status::StatusEffect;

pub use message::{
    BranchExistsChoice, CommitSelectMode, ConflictAutosolveMode, ConflictAutosolveStats,
    ConflictBulkChoice, ConflictBulkScope, ConflictRegionChoice, ConflictRegionResolutionUpdate,
    ContentBytes, InternalMsg, LoadedCommitDetails, LoadedRemotes, Msg, RepoActionKind,
    RepoWatchDegradedReason, WatchReport, WatchWarning, WorktreeListRead, WorktreeSaveBaseline,
    WorktreeSaveOutcome,
};
pub(crate) use repo_command_kind::SubmodulePushCheck;
pub(crate) use repo_command_kind::worktree_checkout_label;
pub use repo_command_kind::{BranchOp, MergetoolRequest, RepoCommandKind};
pub use repo_external_change::{ChangedPaths, MAX_CHANGED_PATHS, RepoExternalChange};
pub use repo_path::RepoPath;
pub use repo_path_list::RepoPathList;
pub use repo_tabs::{RepoTabLocation, RepoTabRead, RepoTabSource, RepoTabTracking, RepoTabsMsg};
pub use stage::{StageGuard, StageRequest, StageSelection, conflicted_stage_paths};
pub use store_event::StoreEvent;

mod fetch;
pub use fetch::FetchMsg;
