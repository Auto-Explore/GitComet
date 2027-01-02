use crate::model::CloneRequest;
use crate::model::GitLogTagFetchMode;
use crate::model::{
    BranchExistsPromptState, CommitRequest, ConflictFileLoadMode, DefaultTagType,
    FileBrowserSettings, ForceDeleteBranchPrompt, ForceRemoveWorktreePrompt,
    GitOperationOuterOutcome, MaintenanceSettings, RemoteSettings, RepoId, SidebarDataRequest,
    SidebarMode, SubmoduleShelve, UnpushedSubmodulesAnswer, UnpushedSubmodulesPrompt,
};
use gitcomet_core::auth::StagedGitAuth;
use gitcomet_core::conflict_session::ConflictSession;
use gitcomet_core::domain::*;
use gitcomet_core::error::Error;
use gitcomet_core::git_operation::{GitOperationEvent, GitOperationId};
use gitcomet_core::process::GitRuntimeState;
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::GitRepository;
use gitcomet_core::services::{
    CheckoutRemoteBranchMode, CommandOutput, CommitOperationOutcome, ConflictSide, ForcePushLease,
    GitHooks, InteractiveRebaseEntry, MergeFastForward, PullMode, RemoteUrlKind, ResetMode,
    SafePushAfterCommitContext, SafePushAfterCommitDecision, SafePushAfterCommitTarget,
    SequencerState, SubmoduleTrustDecision, SubmoduleTrustTarget, WorktreeCheckout,
};
use gitcomet_core::signing_tools::SigningToolsState;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::repo_command_kind::RepoCommandKind;
use super::repo_external_change::RepoExternalChange;
use super::{RepoPath, RepoPathList};

/// A repository's remotes, read with the SSH config that resolves their host
/// aliases to the hosts their web pages are on.
#[derive(Clone, Debug)]
pub struct LoadedRemotes {
    pub remotes: Vec<Remote>,
    pub push_destinations:
        std::collections::BTreeMap<String, gitcomet_core::tag_push::PushDestinations>,
    pub ssh_config: Arc<gitcomet_core::ssh_config::SshConfig>,
}

/// Orders worktree lists read by the explicit loader and the dirty scanner.
/// Construct immediately before reading, inside the worker, so queue delays
/// do not give an older snapshot precedence over a newer one.
#[derive(Clone, Copy, Debug)]
pub struct WorktreeListRead {
    pub(crate) seq: u64,
    pub(crate) completes_load: bool,
}

impl WorktreeListRead {
    pub(crate) fn explicit() -> Self {
        Self::start(true)
    }

    /// Inject a test observation without completing a real loader's request.
    #[cfg(any(test, feature = "test-support"))]
    pub fn observation_for_test() -> Self {
        Self::from_dirty_scan()
    }

    pub(crate) fn from_dirty_scan() -> Self {
        Self::start(false)
    }

    fn start(completes_load: bool) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_READ: AtomicU64 = AtomicU64::new(1);
        Self {
            seq: NEXT_READ.fetch_add(1, Ordering::Relaxed),
            completes_load,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepoActionKind {
    CheckoutBranch,
    CheckoutRemoteBranch,
    CheckoutCommit,
    CherryPickCommit,
    CreateBranch,
    CreateBranchAndCheckout,
    RenameBranch,
    DeleteBranch,
    ForceDeleteBranch,
    DeleteBranches,
    StagePath,
    StagePaths,
    UnstagePath,
    UnstagePaths,
    DiscardWorktreeChangesPath,
    /// The pointer a submodule among the paths goes back to.
    DiscardWorktreeChangesPaths(gitcomet_core::submodule_checkout::DiscardTarget),
    UpdateSubmoduleToRecorded,
    Stash,
    ApplyStash,
    PopStash,
    DropStash,
    StashBranch,
    LockWorktree,
    UnlockWorktree,
    /// Brings the main worktree's branch into a linked worktree.
    UpdateWorktree,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BranchExistsChoice {
    Cancel,
    CheckoutExisting,
    OverwriteAndCheckout,
}

impl RepoActionKind {
    pub(crate) fn delete_branch(force: bool) -> Self {
        if force {
            Self::ForceDeleteBranch
        } else {
            Self::DeleteBranch
        }
    }

    pub(crate) fn changes_tracking(self) -> bool {
        matches!(
            self,
            Self::CheckoutBranch
                | Self::CheckoutRemoteBranch
                | Self::CheckoutCommit
                | Self::CherryPickCommit
                | Self::CreateBranch
                | Self::CreateBranchAndCheckout
                | Self::RenameBranch
                | Self::DeleteBranch
                | Self::ForceDeleteBranch
                | Self::DeleteBranches
                | Self::UpdateWorktree
        )
    }

    pub fn repository_requirement(self) -> RepositoryRequirement {
        match self {
            Self::CreateBranch
            | Self::RenameBranch
            | Self::DeleteBranch
            | Self::ForceDeleteBranch
            | Self::DeleteBranches
            // These act on another worktree, never this one's files.
            | Self::LockWorktree
            | Self::UnlockWorktree
            | Self::UpdateWorktree => RepositoryRequirement::Repository,
            Self::CheckoutBranch
            | Self::CheckoutRemoteBranch
            | Self::CheckoutCommit
            | Self::CherryPickCommit
            | Self::CreateBranchAndCheckout
            | Self::StagePath
            | Self::StagePaths
            | Self::UnstagePath
            | Self::UnstagePaths
            | Self::DiscardWorktreeChangesPath
            | Self::DiscardWorktreeChangesPaths(_)
            | Self::UpdateSubmoduleToRecorded
            | Self::Stash
            | Self::ApplyStash
            | Self::PopStash
            | Self::DropStash
            | Self::StashBranch => RepositoryRequirement::WorkingTree,
        }
    }

    pub(crate) fn status_diff_area(self) -> Option<DiffArea> {
        match self {
            Self::StagePath | Self::StagePaths => Some(DiffArea::Unstaged),
            Self::UnstagePath | Self::UnstagePaths => Some(DiffArea::Staged),
            _ => None,
        }
    }

    /// Whether the action can rewrite files in the checkout (index-only and
    /// ref-only actions cannot).
    pub fn writes_worktree(self) -> bool {
        match self {
            Self::CheckoutBranch
            | Self::CheckoutRemoteBranch
            | Self::CheckoutCommit
            | Self::CherryPickCommit
            | Self::CreateBranchAndCheckout
            | Self::DiscardWorktreeChangesPath
            | Self::DiscardWorktreeChangesPaths(_)
            | Self::UpdateSubmoduleToRecorded
            | Self::Stash
            | Self::ApplyStash
            | Self::PopStash
            | Self::StashBranch => true,
            Self::CreateBranch
            | Self::RenameBranch
            | Self::DeleteBranch
            | Self::ForceDeleteBranch
            | Self::DeleteBranches
            | Self::StagePath
            | Self::StagePaths
            | Self::UnstagePath
            | Self::UnstagePaths
            | Self::DropStash
            | Self::LockWorktree
            | Self::UnlockWorktree
            | Self::UpdateWorktree => false,
        }
    }

    pub(crate) fn hook_activity_label(self) -> &'static str {
        match self {
            Self::CheckoutBranch | Self::CheckoutRemoteBranch | Self::CheckoutCommit => "Checkout",
            Self::CherryPickCommit => "Cherry-pick",
            Self::CreateBranch => "Create branch",
            Self::CreateBranchAndCheckout => "Create branch and checkout",
            Self::RenameBranch => "Rename branch",
            Self::DeleteBranch | Self::ForceDeleteBranch | Self::DeleteBranches => "Delete branch",
            Self::StagePath | Self::StagePaths => "Stage",
            Self::UnstagePath | Self::UnstagePaths => "Unstage",
            Self::DiscardWorktreeChangesPath | Self::DiscardWorktreeChangesPaths(_) => {
                "Discard changes"
            }
            Self::UpdateSubmoduleToRecorded => "Update submodule",
            Self::Stash => "Stash",
            Self::ApplyStash => "Apply stash",
            Self::PopStash => "Pop stash",
            Self::DropStash => "Drop stash",
            Self::StashBranch => "Create branch from stash",
            Self::LockWorktree => "Lock worktree",
            Self::UnlockWorktree => "Unlock worktree",
            Self::UpdateWorktree => "Update worktree from main",
        }
    }
}

/// How a history-row click mutates the commit selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitSelectMode {
    /// Plain click: collapse to the clicked commit.
    Single,
    /// Ctrl/Cmd click: add or remove the clicked commit.
    Toggle,
    /// Shift click: select the range between the anchor and the clicked commit.
    Range,
    /// Move focus to the clicked commit while preserving an existing
    /// multi-selection that already contains it (used by right-click so the
    /// details pane follows the menu target); collapses to the clicked commit
    /// when it is not part of the selection.
    PreserveIfSelected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictAutosolveMode {
    Safe,
    Regex,
    History,
}

impl ConflictAutosolveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Regex => "regex",
            Self::History => "history",
        }
    }
}

/// A KDiff3-style source choice applied in bulk. The blocks it reaches depend
/// on the [`ConflictBulkScope`] it is dispatched with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictBulkChoice {
    Base,
    Ours,
    Theirs,
    Both,
}

/// Which blocks a bulk choice reaches, mirroring KDiff3's `chooseGlobal`
/// `bConflictsOnly` / `bWhiteSpaceOnly` pair.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ConflictBulkScope {
    /// "Choose A/B/C Everywhere": every merge-plan delta, including the ones
    /// the planner already selected automatically.
    #[default]
    AllDeltas,
    /// "Choose A/B/C for All Unsolved Whitespace Conflicts": only blocks still
    /// unresolved and classified as whitespace-only, skipping hand-edited ones.
    UnsolvedWhitespace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictRegionChoice {
    Base,
    Ours,
    Theirs,
    Both,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConflictRegionResolutionUpdate {
    pub region_index: usize,
    pub resolution: gitcomet_core::conflict_session::ConflictRegionResolution,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeSaveOutcome {
    WriteFailed,
    Written,
    WrittenAndStaged,
    WrittenButStageFailed,
}

impl Msg {
    pub fn reject_worktree_save(&self) {
        if let Self::SaveWorktreeFile {
            completion: Some(reply),
            ..
        } = self
        {
            let _ = reply.try_send(WorktreeSaveOutcome::WriteFailed);
        }
    }
}

impl WorktreeSaveOutcome {
    pub fn written(self) -> bool {
        !matches!(self, Self::WriteFailed)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorktreeSaveBaseline {
    DeriveFromLoadedConflict,
    /// An editor can outlive a close and reopen of the same repository.
    Resolver {
        lifetime: u64,
        contents: Option<Arc<[u8]>>,
    },
    Absent,
    Present(Arc<[u8]>),
}

pub use gitcomet_core::conflict_session::ConflictAutosolveStats;

/// A watcher report (carried by [`Msg::RepoWatchReport`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatchReport {
    /// The repository's coverage, shown beside its changes.
    Coverage(crate::model::RepoWatchCoverage),
    /// Watching got worse and the user is warned once.
    Degraded(WatchWarning),
}

/// What a watch warning tells the user.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatchWarning {
    Partial(RepoWatchDegradedReason),
    /// A linked worktree's watcher could not start. It has no indicator.
    LinkedUnavailable,
}

/// Why the file-system watcher is in a degraded state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RepoWatchDegradedReason {
    /// Some locations to watch could not be listed, so their changes can be missed.
    DiscoveryIncomplete,
    /// Ignore/configuration inputs could not be read; existing selective coverage is retained.
    IgnorePolicyFailed,
    /// The worktree exceeds its watch budget; only the worktree root and Git
    /// metadata retain coverage. Carries a lower bound on the folder count.
    TooManyFolders { dir_count: usize },
    /// Some native registrations failed, so coverage is incomplete. Carries the
    /// number of locations that could not be watched.
    WatchLimitReached { unwatched_dirs: usize },
}

// Dispatch keeps internal messages inline so the hot reducer path does not
// require an additional allocation for every effect completion.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, strum::IntoStaticStr)]
pub enum Msg {
    OpenDocumentRepository {
        path: PathBuf,
        activate: bool,
    },
    RememberDocumentInRepository {
        repo_id: RepoId,
        path: PathBuf,
    },
    FilesystemRequest(gitcomet_core::filesystem::Request),
    FilesystemProgress(gitcomet_core::filesystem::Progress),
    AcknowledgeFilesystemResults(Vec<gitcomet_core::filesystem::OperationId>),
    /// The UI has read how these worktree removals ended.
    AcknowledgeWorktreeRemovals(Vec<u64>),
    FilesystemJournalUpdated {
        undo: bool,
        redo: bool,
    },
    FilesystemFinished(gitcomet_core::filesystem::OperationResult),
    FilesystemPathsChanged {
        operation: gitcomet_core::filesystem::OperationId,
        changes: Vec<gitcomet_core::filesystem::PathChange>,
        journal: Option<gitcomet_core::filesystem::JournalMove>,
    },
    SelectExplorerPath {
        repo_id: RepoId,
        path: PathBuf,
        visible: Vec<PathBuf>,
        toggle: bool,
        range: bool,
        context_menu: bool,
    },
    FocusExplorerPath {
        repo_id: RepoId,
        path: PathBuf,
    },
    SelectAllExplorerPaths {
        repo_id: RepoId,
        visible: Vec<PathBuf>,
    },
    /// Only supplied flags change; omitted flags retain their current values.
    SetExplorerVisibility {
        repo_id: RepoId,
        hidden: Option<bool>,
        ignored: Option<bool>,
    },
    IndexedHistory(crate::indexed_history::IndexedHistoryMsg),
    DiffSession(crate::diff_session::DiffSessionMsg),
    HistoryAuthors(crate::history_authors::HistoryAuthorsMsg),
    HistoryFind(crate::history_find::HistoryFindMsg),
    OpenRepo(PathBuf),
    /// Opens a repository candidate supplied by an external file-system drop.
    /// The candidate is not persisted until the backend has opened it
    /// successfully, and any open failure discards its temporary tab.
    OpenRepoFromExternalDrop(PathBuf),
    /// Opens a repository just cloned with its submodules asked for, and
    /// updates them once it has opened.
    OpenRepoThenUpdateSubmodules(PathBuf),
    /// Release failure receipts already observed by the window, retaining any
    /// newer failures that arrived while the acknowledgement was queued.
    AcknowledgeRepoOpenFailures {
        through_revision: u64,
    },
    /// Release notifications the window has shown, retaining any pushed after
    /// `through_seq` while the acknowledgement was queued. The store worker
    /// applies it with its next state change rather than publishing for it.
    AcknowledgeNotifications {
        through_seq: u64,
    },
    /// Release the diagnostics and command results the window has shown for
    /// this repository lifetime, retaining any appended after them. Applied
    /// with the store's next state change, like `AcknowledgeNotifications`.
    AcknowledgeRepoFeedback {
        repo_id: RepoId,
        lifetime: u64,
        diagnostics_through_seq: u64,
        command_log_through_seq: u64,
    },
    RestoreSession {
        open_repos: Vec<PathBuf>,
        active_repo: Option<PathBuf>,
    },
    CloseRepo {
        repo_id: RepoId,
    },
    /// Remove a repository from this store because ownership moved to another
    /// window. Unlike a close, this must not add the still-open repository to
    /// the Recently Closed list.
    MoveRepoOut {
        repo_id: RepoId,
    },
    CloseRepos {
        repo_ids: Vec<RepoId>,
        activate_after: Option<RepoId>,
    },
    /// An error to show the user: a diagnostic of the repo, or an app
    /// notification without one.
    ReportError {
        repo_id: Option<RepoId>,
        message: String,
    },
    DismissRepoError {
        repo_id: RepoId,
    },
    CancelGitOperation {
        repo_id: RepoId,
        operation_id: GitOperationId,
    },
    SubmitAuthPrompt {
        generation: u64,
        username: Option<String>,
        secret: String,
    },
    CancelAuthPrompt,
    SetGitRuntimeState(GitRuntimeState),
    SetSigningToolsState(SigningToolsState),
    SetLargeFileToolsState(gitcomet_core::large_file_tools::LargeFileToolsState),
    SetCommitSignatureTargets {
        repo_id: RepoId,
        epoch: u64,
        commit_ids: Arc<[CommitId]>,
    },
    SetRemoteUrlPolicy(RemoteUrlPolicy),
    /// A product that chooses the commit identity itself came or went.
    CommitIdentityResolverChanged {
        installed: bool,
    },
    SetGitLogSettings {
        show_history_tags: bool,
        tag_fetch_mode: GitLogTagFetchMode,
        verify_commit_signatures: bool,
    },
    SetRemoteSettings(RemoteSettings),
    SetMaintenanceSettings(MaintenanceSettings),
    SetSubmoduleSettings(crate::model::SubmoduleSettings),
    SetFileBrowserSettings(FileBrowserSettings),
    SetLargeFileSettings(crate::model::LargeFileSettings),
    /// The resolved hidden-refs setting; every all-branches walk leaves these out.
    SetHistoryHiddenRefs(gitcomet_core::services::HistoryRefFilter),
    SetDefaultTagType(DefaultTagType),
    SetActiveRepo {
        repo_id: RepoId,
    },
    RepoTabs(super::RepoTabsMsg),
    /// Linked worktrees against the main worktree, and locking them.
    WorktreeOps(crate::worktree_ops::WorktreeOpsMsg),
    ReloadRepo {
        repo_id: RepoId,
    },
    PreviewDisableBareMode {
        repo_id: RepoId,
    },
    DisableBareMode {
        repo_id: RepoId,
        preview: Arc<BareConversionPreview>,
    },
    ClearBareConversionPreview {
        repo_id: RepoId,
    },
    RepoActivated {
        repo_id: RepoId,
    },
    /// A [`WatchLease`](crate::store::WatchLease) was taken or dropped. Sent
    /// by the lease itself; not meant for dispatch by hand.
    AcquireWatchLease {
        repo_id: RepoId,
        lifetime: u64,
    },
    ReleaseWatchLease {
        repo_id: RepoId,
        lifetime: u64,
    },
    /// Keep a linked worktree watched independently of the active repository.
    WatchWorktree {
        repo_id: RepoId,
        lifetime: u64,
        path: PathBuf,
        watch: bool,
    },
    WorktreeExternallyChanged {
        repo_id: RepoId,
        lifetime: u64,
        path: PathBuf,
        change: RepoExternalChange,
    },
    RepoExternallyChanged {
        repo_id: RepoId,
        change: RepoExternalChange,
    },
    /// What the file-system watcher saw of its own coverage. Where it is incomplete, the
    /// repository still refreshes when the window regains focus.
    RepoWatchReport {
        repo_id: RepoId,
        report: WatchReport,
    },
    UpdateRepositoryPreference {
        repo_id: RepoId,
        update: crate::model::RepositoryPreferenceUpdate,
    },
    ApplyRepositoryPreferences(crate::model::RepositoryPreferencesSnapshot),
    HistoryFilter(crate::history_filter::HistoryFilterMsg),
    LoadMoreHistory {
        repo_id: RepoId,
    },
    SelectCommit {
        request_id: Option<u64>,
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// Modifier-aware history selection. `visible_order` (the visible commit
    /// ids in log order) is only provided for `Range` clicks.
    SelectCommitMulti {
        request_id: Option<u64>,
        repo_id: RepoId,
        commit_id: CommitId,
        mode: CommitSelectMode,
        clicked_index: Option<usize>,
        visible_order: Option<Vec<CommitId>>,
    },
    ToggleHistoryWorkingTree {
        request_id: Option<u64>,
        repo_id: RepoId,
        tree: crate::model::SelectedWorkingTree,
    },
    ClearCommitSelection {
        request_id: Option<u64>,
        repo_id: RepoId,
        /// Return to History in the same navigation step, unless a file preview
        /// follows the selection. A split or detached diff stays open.
        close_diff: bool,
    },
    /// Compare two points (commits, or branch/tag tips resolved to commit ids).
    /// `from` is the base/older side. Loads the changed-file list and drives the
    /// whole-range patch into the diff pane.
    CompareCommitRange {
        repo_id: RepoId,
        from: CommitId,
        to: CommitId,
        from_label: String,
        to_label: String,
    },
    /// Compare a commit/branch/tag (resolved to `from`) against the live working
    /// tree. Loads the changed-file list; the tip tracks uncommitted changes.
    CompareWithWorkingTree {
        repo_id: RepoId,
        from: CommitId,
        from_label: String,
    },
    /// A comparison with explicit options (a merge-base comparison, or one
    /// that lists untracked files). `to: None` is the working tree.
    CompareWithOptions {
        repo_id: RepoId,
        from: CommitId,
        to: Option<CommitId>,
        options: gitcomet_core::services::ComparisonOptions,
        from_label: String,
        to_label: String,
    },
    /// Clear an active range comparison, returning to single/empty selection.
    ClearComparison {
        repo_id: RepoId,
    },
    /// Mark a commit/branch/tag (resolved to `commit_id`) as the base for a
    /// later "Compare with marked".
    MarkForComparison {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    /// Compare the previously marked point (base) against this commit/branch/tag.
    CompareWithMarked {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    /// Forget the marked-for-comparison point.
    ClearComparisonMark {
        repo_id: RepoId,
    },
    SelectDiff {
        repo_id: RepoId,
        target: DiffTarget,
    },
    FollowDiffToFirstRow {
        repo_id: RepoId,
        commit_id: CommitId,
        diff_target_rev: u64,
        first_row: Option<crate::model::DiffFollowRow>,
    },
    /// Read the open file `path` with the user's encoding, line ending or tab
    /// size; an empty value restores the attribute/detected defaults.
    SetTextOverride {
        repo_id: RepoId,
        path: PathBuf,
        value: gitcomet_core::text_format::TextOverride,
    },
    OpenInlineSubmoduleDiff {
        repo_id: RepoId,
        origin: crate::model::ForeignDiffOrigin,
        submodule_repo_path: PathBuf,
        parent_submodule_path: PathBuf,
        entries: std::sync::Arc<[crate::model::InlineSubmoduleDiffEntry]>,
        selected_ix: usize,
    },
    SelectInlineSubmoduleDiff {
        repo_id: RepoId,
        selected_ix: usize,
    },
    CloseInlineSubmoduleDiff {
        repo_id: RepoId,
    },
    SelectConflictDiff {
        repo_id: RepoId,
        path: PathBuf,
    },
    ClearDiffSelection {
        repo_id: RepoId,
    },
    EnsureSidebarData {
        repo_id: RepoId,
        request: SidebarDataRequest,
    },
    LoadStashes {
        repo_id: RepoId,
    },
    LoadConflictFile {
        repo_id: RepoId,
        path: PathBuf,
        mode: ConflictFileLoadMode,
    },
    LoadReflog {
        repo_id: RepoId,
    },
    LoadRecentCommitMessages {
        repo_id: RepoId,
        limit: usize,
    },
    /// Full `%B` message of a single commit, for the history hover card.
    /// Message-only, so it skips the tree diff `commit_details` pays for.
    LoadHoverCommitMessage {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    FileHistory {
        repo_id: RepoId,
        action: super::FileHistoryAction,
    },
    LoadBlame {
        repo_id: RepoId,
        path: PathBuf,
        source: gitcomet_core::domain::BlameSource,
    },
    LoadWorktrees {
        repo_id: RepoId,
    },
    /// Uncommitted-change counts for the other linked worktrees. Opens a
    /// throwaway handle per worktree path, so it is scheduled deliberately
    /// rather than on every refresh.
    LoadWorktreeDirty {
        repo_id: RepoId,
    },
    /// Select the history row for a linked worktree's uncommitted changes, so
    /// the details pane shows that worktree's files instead of a commit.
    SelectWorktreeUncommitted {
        request_id: Option<u64>,
        repo_id: RepoId,
        path: PathBuf,
    },
    /// On-demand load of tip-commit author/date/summary for every ref. Only
    /// requested by pickers that render it.
    LoadRefMetadata {
        repo_id: RepoId,
    },
    LoadSubmodules {
        repo_id: RepoId,
    },
    LoadTags {
        repo_id: RepoId,
    },
    LoadRemoteTags {
        repo_id: RepoId,
    },
    RefreshBranches {
        repo_id: RepoId,
    },
    LoadFileBrowser {
        repo_id: RepoId,
        source: FileSource,
    },
    ToggleFileBrowserDir {
        repo_id: RepoId,
        path: PathBuf,
    },
    /// Expand or collapse `path` in the file explorer together with every
    /// directory beneath it. The whole tree is enumerated up front, so the
    /// descendants are already known without loading anything.
    SetFileBrowserDirExpandedRecursive {
        repo_id: RepoId,
        path: PathBuf,
        expanded: bool,
    },
    SetFileBrowserSearch {
        repo_id: RepoId,
        query: String,
    },
    /// Expand every directory leading to `path` in the file explorer, so the
    /// row for that file becomes visible. Clears any active file search.
    RevealFileBrowserPath {
        repo_id: RepoId,
        path: PathBuf,
    },
    SetFileBrowserSource {
        repo_id: RepoId,
        source: FileSource,
    },
    OpenFileContent {
        repo_id: RepoId,
        source: FileSource,
        path: PathBuf,
    },
    /// Open `path` as an editable buffer over the working-tree file. Always
    /// edits the workspace copy, so it re-targets the working tree even when it
    /// was invoked from a commit's file list.
    OpenFileEditor {
        repo_id: RepoId,
        path: PathBuf,
    },
    /// Leave the editor, restoring the diff or read-only content preview that
    /// opened it. *Entering* always goes through `OpenFileEditor`, which
    /// re-targets the working tree while retaining that return destination.
    ExitDiffEditMode {
        repo_id: RepoId,
    },
    /// Open the given file as it was in the parent of `commit_id` (the
    /// revision just before that commit's change). The parent is resolved
    /// asynchronously; if `commit_id` is a root commit this is a no-op.
    OpenFileAtCommitParent {
        repo_id: RepoId,
        commit_id: CommitId,
        path: PathBuf,
    },
    /// Open the file's content at `commit_id`, resolving `path` to the name the
    /// file has in that commit's tree (following renames) before opening. Used
    /// by the file-history list so navigating across a rename does not look up a
    /// name that is absent from the target commit's tree. Resolved
    /// asynchronously; falls back to `path` when no rename mapping is found.
    OpenFileAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        path: PathBuf,
    },
    ShowFileChangesAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        path: PathBuf,
    },
    BrowseRepositoryAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// Show a commit referenced from elsewhere — a SHA in a commit message, a
    /// branch tip — without waiting for the history walk to reach its row.
    ///
    /// `reference` may be abbreviated. It is resolved against the object
    /// database, so an ambiguous or unknown reference is reported instead of
    /// sending the log on a walk that can only end in silence.
    ///
    /// `request` grows with each reveal the UI starts. The store acknowledges
    /// it in `HistoryState::reveal_ack`, so History can tell when `reference`
    /// has resolved to the commit whose row it looks for.
    RevealCommit {
        repo_id: RepoId,
        reference: CommitId,
        request: u64,
    },
    /// History has no row for the commit the pending reveal resolved to.
    CommitOutsideLog {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// The history view has finished (or given up on) the pending reveal.
    FinishCommitReveal {
        repo_id: RepoId,
    },
    /// Resolve `reference` and report what commit it names, without selecting
    /// anything. Backs the Reveal Commit dialog's preview row, which has to be
    /// able to show a commit the user has not committed to jumping to yet.
    ///
    /// Unlike [`Msg::RevealCommit`] this never touches the selection, so it is
    /// safe to issue on every keystroke; the reducer's request counter drops
    /// replies a later lookup has overtaken.
    ResolveCommitLookup {
        repo_id: RepoId,
        reference: CommitId,
        purpose: crate::model::CommitLookupPurpose,
    },
    /// Exit file browsing and keep the explorer on the working tree.
    ResetBrowseToLive {
        repo_id: RepoId,
    },
    /// Step back through the cross-file viewer history (browser-style),
    /// replaying the previously viewed file/version without recording it.
    ViewerNavBack {
        repo_id: RepoId,
    },
    /// Step forward through the cross-file viewer history.
    ViewerNavForward {
        repo_id: RepoId,
    },
    Navigation(super::NavigationMsg),
    SetSidebarMode {
        mode: SidebarMode,
    },
    StageHunk {
        repo_id: RepoId,
        patch: ContentBytes,
    },
    ApplyPreparedDiffPatch {
        repo_id: RepoId,
        lifetime: u64,
        view: Option<crate::diff_session::DiffViewId>,
        file_rev: u64,
        generation: u64,
        prepared: std::sync::Arc<gitcomet_core::patch_action::PreparedDiffPatch>,
    },
    UnstageHunk {
        repo_id: RepoId,
        patch: ContentBytes,
    },
    ApplyWorktreePatch {
        repo_id: RepoId,
        patch: ContentBytes,
        reverse: bool,
    },
    CheckoutBranch {
        repo_id: RepoId,
        name: String,
    },
    CheckoutRemoteBranch {
        repo_id: RepoId,
        remote: String,
        branch: String,
        local_branch: String,
        mode: CheckoutRemoteBranchMode,
    },
    CheckoutCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    CherryPickCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        commit: bool,
        mainline: Option<usize>,
        summary: String,
    },
    RevertCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        commit: bool,
        mainline: Option<usize>,
        summary: String,
    },
    /// Applies files' change from a commit or comparison.
    ApplyFileChange {
        repo_id: RepoId,
        target: gitcomet_core::domain::ApplyChangeTarget,
        commit: bool,
        commit_retry: Option<gitcomet_core::domain::ApplyFileChangeRetry>,
    },
    CreateBranch {
        repo_id: RepoId,
        name: String,
        target: String,
    },
    CreateBranchAndCheckout {
        repo_id: RepoId,
        name: String,
        target: String,
        /// Reset the branch to `target` first when a branch with this name
        /// already exists, instead of failing with "already exists".
        force: bool,
    },
    ResolveBranchExistsPrompt {
        prompt: BranchExistsPromptState,
        choice: BranchExistsChoice,
    },
    ShowBranchExistsPrompt {
        prompt: BranchExistsPromptState,
    },
    AnswerForceDeleteBranchPrompt {
        prompt: ForceDeleteBranchPrompt,
        force: bool,
    },
    RenameBranch {
        repo_id: RepoId,
        old_name: String,
        new_name: String,
        /// Replace an existing `new_name` instead of failing with "already exists".
        force: bool,
    },
    DeleteBranch {
        repo_id: RepoId,
        name: String,
    },
    ForceDeleteBranch {
        repo_id: RepoId,
        name: String,
    },
    /// Delete every named local branch in one action.
    ///
    /// `force` picks `-D` over `-d` for the whole batch: a folder of finished
    /// feature branches is exactly the case where an unforced delete fails on
    /// every one of them, so the choice is made once up front rather than
    /// escalated per branch.
    DeleteBranches {
        repo_id: RepoId,
        names: Vec<String>,
        force: bool,
    },
    CloneRepo {
        request: CloneRequest,
    },
    AbortCloneRepo {
        dest: PathBuf,
    },
    ExportPatch {
        repo_id: RepoId,
        commit_ids: Arc<[CommitId]>,
        dest: PathBuf,
    },
    ApplyPatch {
        repo_id: RepoId,
        patch: PathBuf,
    },
    AddWorktree {
        repo_id: RepoId,
        path: PathBuf,
        checkout: WorktreeCheckout,
        /// Open the new worktree in a tab once git has created it.
        open_after: bool,
    },
    RemoveWorktree {
        repo_id: RepoId,
        path: PathBuf,
        /// The local branch to delete once the worktree is gone.
        delete_branch: Option<String>,
    },
    ForceRemoveWorktree {
        repo_id: RepoId,
        path: PathBuf,
        delete_branch: Option<String>,
    },
    AnswerForceRemoveWorktreePrompt {
        prompt: ForceRemoveWorktreePrompt,
        force: bool,
    },
    AnswerUnpushedSubmodulesPrompt {
        prompt: UnpushedSubmodulesPrompt,
        answer: UnpushedSubmodulesAnswer,
    },
    DismissUnpushedSubmodulesPrompt {
        prompt: UnpushedSubmodulesPrompt,
    },
    /// Runs the stopped checkout again with the policy the user picked.
    AnswerSubmoduleCheckoutPrompt {
        prompt: crate::model::SubmoduleCheckoutPrompt,
        policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
    },
    DismissSubmoduleCheckoutPrompt {
        prompt: crate::model::SubmoduleCheckoutPrompt,
    },
    /// Checks a first-level submodule out at the commit its parent records,
    /// guarded against losing work in it.
    UpdateSubmoduleToRecorded {
        repo_id: RepoId,
        path: PathBuf,
    },
    /// Pushes each submodule commit, then runs `then` again.
    PushSubmodules {
        repo_id: RepoId,
        pointers: Vec<SubmodulePointer>,
        then: Box<super::RepoCommandKind>,
    },
    AddSubmodule {
        repo_id: RepoId,
        url: String,
        path: PathBuf,
        branch: Option<String>,
        name: Option<String>,
        force: bool,
    },
    AddSubmoduleTrusted {
        repo_id: RepoId,
        url: String,
        path: PathBuf,
        branch: Option<String>,
        name: Option<String>,
        force: bool,
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    UpdateSubmodules {
        repo_id: RepoId,
    },
    UpdateSubmodulesTrusted {
        repo_id: RepoId,
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    LoadSubmodule {
        repo_id: RepoId,
        path: PathBuf,
    },
    LoadSubmoduleTrusted {
        repo_id: RepoId,
        path: PathBuf,
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    /// The user answered the submodule trust prompt.
    AnswerSubmoduleTrustPrompt {
        confirmed: bool,
    },
    ChangeSubmodulePointer {
        repo_id: RepoId,
        path: PathBuf,
        reference: String,
    },
    RemoveSubmodule {
        repo_id: RepoId,
        path: PathBuf,
    },
    StagePath {
        repo_id: RepoId,
        path: PathBuf,
    },
    StagePaths {
        repo_id: RepoId,
        paths: super::StageRequest,
    },
    UnstagePath {
        repo_id: RepoId,
        path: PathBuf,
    },
    UnstagePaths {
        repo_id: RepoId,
        paths: RepoPathList,
    },
    DiscardWorktreeChangesPath {
        repo_id: RepoId,
        path: PathBuf,
    },
    DiscardWorktreeChangesPaths {
        repo_id: RepoId,
        paths: Vec<PathBuf>,
        /// The pointer a submodule among `paths` goes back to.
        target: gitcomet_core::submodule_checkout::DiscardTarget,
    },
    SaveWorktreeFile {
        repo_id: RepoId,
        path: PathBuf,
        contents: ContentBytes,
        expected_contents: WorktreeSaveBaseline,
        stage: bool,
        completion: Option<smol::channel::Sender<WorktreeSaveOutcome>>,
    },
    /// Append patterns to the repository-root `.gitignore`, creating it when
    /// absent. Patterns already present are skipped, so re-running is a no-op.
    AppendGitignorePatterns {
        repo_id: RepoId,
        patterns: Vec<String>,
    },
    /// Run a Git LFS or git-annex operation through the tool.
    RunLargeFileCommand {
        repo_id: RepoId,
        command: gitcomet_core::large_files::LargeFileCommand,
    },
    /// Reload Git LFS locks from the server; never polled.
    LoadLfsLocks {
        repo_id: RepoId,
    },
    /// Ask git-annex where the displayed content keys are.
    LoadAnnexWhereis {
        repo_id: RepoId,
        keys: Vec<String>,
    },
    /// List local annexed content no file uses any more.
    LoadAnnexUnused {
        repo_id: RepoId,
    },
    /// Append one rule line to the repository-root `.gitattributes`, creating
    /// it when absent; skipped when it is already the last rule.
    AppendGitattributesRule {
        repo_id: RepoId,
        rule: String,
    },
    Commit {
        repo_id: RepoId,
        request: CommitRequest,
    },
    /// `Commit`, after stashing the changes in the submodules `shelve` names
    /// in the commit's own step; a failed stash commits nothing.
    CommitShelvingSubmodules {
        repo_id: RepoId,
        request: CommitRequest,
        shelve: SubmoduleShelve,
    },
    /// Commits in the submodule tab `child`, then records the new commit in
    /// its parent's tab alone with `parent_message`; with push after commit,
    /// pushes the submodule first and the parent after it. `shelve` stashes
    /// the submodule's own submodules first, as `CommitShelvingSubmodules`.
    CommitLinked {
        child: RepoId,
        request: CommitRequest,
        parent_message: String,
        shelve: Option<SubmoduleShelve>,
    },
    AnswerLinkedPushPrompt {
        prompt: crate::model::LinkedPushPrompt,
        choice: crate::model::LinkedPushChoice,
    },
    SafePushAfterCommit {
        repo_id: RepoId,
        context: SafePushAfterCommitContext,
    },
    Fetch(super::FetchMsg),
    GitFlow(super::GitFlowMsg),
    PruneMergedBranches {
        repo_id: RepoId,
    },
    PruneLocalTags {
        repo_id: RepoId,
    },
    /// The user accepted git's maintenance recommendation.
    StartRepoMaintenance {
        repo_id: RepoId,
    },
    /// "Remind me later" on the maintenance recommendation.
    SnoozeRepoMaintenance {
        repo_id: RepoId,
    },
    Pull {
        repo_id: RepoId,
        mode: PullMode,
    },
    PullBranch {
        repo_id: RepoId,
        remote: String,
        branch: String,
    },
    MergeRef {
        repo_id: RepoId,
        reference: String,
        fast_forward: MergeFastForward,
    },
    SquashRef {
        repo_id: RepoId,
        reference: String,
    },
    PushWithTags {
        repo_id: RepoId,
        push: super::TagPushCommand,
    },
    PreviewTagPush {
        repo_id: RepoId,
        opening: crate::model::RepoLifetime,
        request: gitcomet_core::tag_push::TagPushRequest,
        cancellation: gitcomet_core::services::CancellationToken,
    },
    Push {
        repo_id: RepoId,
    },
    PushAfterCommit {
        repo_id: RepoId,
        target: SafePushAfterCommitTarget,
        set_upstream: bool,
        hooks: GitHooks,
    },
    ForcePush {
        repo_id: RepoId,
    },
    ForcePushWithLease {
        repo_id: RepoId,
        lease: ForcePushLease,
    },
    PushSetUpstream {
        repo_id: RepoId,
        remote: String,
        branch: String,
    },
    DeleteRemoteBranch {
        repo_id: RepoId,
        remote: String,
        branch: String,
    },
    /// Delete several branches on one remote. Kept to a single remote so it
    /// stays one `git push --delete` rather than a round trip per branch.
    DeleteRemoteBranches {
        repo_id: RepoId,
        remote: String,
        branches: Vec<String>,
    },
    Reset {
        repo_id: RepoId,
        target: String,
        mode: ResetMode,
    },
    /// Builds the squash message preview for the current multi-selection so
    /// the squash prompt can prefill its message input.
    PrepareSquash {
        repo_id: RepoId,
    },
    /// Squashes the linear range `oldest..=expected_head` into one commit.
    /// The reducer re-validates the range against the current selection and
    /// log before emitting the effect.
    SquashCommits {
        repo_id: RepoId,
        oldest: CommitId,
        expected_head: CommitId,
        message: String,
        count: usize,
    },
    /// Replaces the message of `commit_id`: HEAD, or a commit on HEAD's
    /// linear first-parent history. The backend re-validates the target.
    RewordCommit {
        repo_id: RepoId,
        request_id: crate::model::RewordRequestId,
        commit_id: CommitId,
        message: String,
    },
    ContinueRewordCommit {
        repo_id: RepoId,
        request_id: crate::model::RewordRequestId,
    },
    /// Releases the editor's acknowledgment; does not cancel Git work.
    DismissRewordCommit {
        repo_id: RepoId,
        request_id: crate::model::RewordRequestId,
    },
    Rebase {
        repo_id: RepoId,
        onto: String,
    },
    RebaseContinue {
        repo_id: RepoId,
    },
    RebaseAbort {
        repo_id: RepoId,
    },
    LoadInteractiveRebaseSetup {
        repo_id: RepoId,
        base: String,
    },
    OpenInteractiveCherryPickSetup {
        repo_id: RepoId,
        entries: Vec<InteractiveRebaseEntry>,
        source_colors: Vec<(String, u8)>,
    },
    InteractiveRebase {
        repo_id: RepoId,
        base: String,
        entries: Vec<InteractiveRebaseEntry>,
    },
    InteractiveCherryPick {
        repo_id: RepoId,
        entries: Vec<InteractiveRebaseEntry>,
        /// False merges every pick into the index without committing.
        commit: bool,
    },
    CancelInteractiveRebaseSetup {
        repo_id: RepoId,
    },
    CancelInteractiveCherryPickSetup {
        repo_id: RepoId,
    },
    MergeAbort {
        repo_id: RepoId,
    },
    CreateTag {
        repo_id: RepoId,
        name: String,
        target: String,
        message: Option<String>,
        annotated: bool,
    },
    DeleteTag {
        repo_id: RepoId,
        name: String,
    },
    PushTag {
        repo_id: RepoId,
        remote: String,
        name: String,
    },
    /// Updates a named branch, publishes commits or changes its upstream.
    BranchOp {
        repo_id: RepoId,
        op: super::BranchOp,
    },
    DeleteRemoteTag {
        repo_id: RepoId,
        remote: String,
        name: String,
    },
    AddRemote {
        repo_id: RepoId,
        name: String,
        url: String,
    },
    RemoveRemote {
        repo_id: RepoId,
        name: String,
    },
    SetRemoteUrl {
        repo_id: RepoId,
        name: String,
        url: String,
        kind: RemoteUrlKind,
    },
    CheckoutConflictSide {
        repo_id: RepoId,
        path: PathBuf,
        side: ConflictSide,
    },
    AcceptConflictDeletion {
        repo_id: RepoId,
        path: PathBuf,
    },
    CheckoutConflictBase {
        repo_id: RepoId,
        path: PathBuf,
    },
    LaunchMergetool {
        repo_id: RepoId,
        merge: super::MergetoolRequest,
    },
    RecordConflictAutosolveTelemetry {
        repo_id: RepoId,
        path: Option<PathBuf>,
        mode: ConflictAutosolveMode,
        total_conflicts_before: usize,
        total_conflicts_after: usize,
        unresolved_before: usize,
        unresolved_after: usize,
        stats: ConflictAutosolveStats,
    },
    ConflictSetHideResolved {
        repo_id: RepoId,
        path: RepoPath,
        hide_resolved: bool,
    },
    ConflictApplyBulkChoice {
        repo_id: RepoId,
        path: RepoPath,
        choice: ConflictBulkChoice,
        scope: ConflictBulkScope,
    },
    ConflictSetRegionChoice {
        repo_id: RepoId,
        path: RepoPath,
        region_index: usize,
        choice: ConflictRegionChoice,
    },
    /// Toggle one merge source, appending it after already-selected sources.
    ConflictToggleRegionSource {
        repo_id: RepoId,
        path: RepoPath,
        origin: Arc<super::ConflictRegionOrigin>,
        region_index: usize,
        source: gitcomet_core::merge::MergeSource,
    },
    /// Replace a region's complete ordered source selection.
    ConflictReplaceRegionSelection {
        repo_id: RepoId,
        path: RepoPath,
        origin: Arc<super::ConflictRegionOrigin>,
        region_index: usize,
        selection: gitcomet_core::merge::OrderedSelection,
    },
    /// Toggle one source on a semantic merge-plan block. Unlike region
    /// actions, this also addresses automatically selected deltas that do not
    /// render conflict markers.
    ConflictTogglePlanBlockSource {
        repo_id: RepoId,
        path: RepoPath,
        origin: Arc<super::ConflictPlanOrigin>,
        block_id: gitcomet_core::merge::MergeBlockId,
        source: gitcomet_core::merge::MergeSource,
    },
    /// Replace a semantic merge-plan block's complete ordered selection.
    ConflictReplacePlanBlockSelection {
        repo_id: RepoId,
        path: RepoPath,
        origin: Arc<super::ConflictPlanOrigin>,
        block_id: gitcomet_core::merge::MergeBlockId,
        selection: gitcomet_core::merge::OrderedSelection,
    },
    ConflictSyncRegionResolutions {
        repo_id: RepoId,
        path: RepoPath,
        origin: Arc<super::ConflictRegionOrigin>,
        updates: Vec<ConflictRegionResolutionUpdate>,
    },
    ConflictApplyAutosolve {
        repo_id: RepoId,
        path: RepoPath,
        mode: ConflictAutosolveMode,
        whitespace_normalize: bool,
    },
    ConflictResetResolutions {
        repo_id: RepoId,
        path: RepoPath,
    },
    /// Split: rewrite one in-memory conflict block into 2–3 blocks
    /// at block-local line boundaries.
    ConflictSplitRegion {
        repo_id: RepoId,
        path: RepoPath,
        region_index: usize,
        boundaries: gitcomet_core::conflict_session::ConflictRegionSplitBoundaries,
        /// Resolver revision from which the region index and boundaries were
        /// calculated. Stale requests are rejected before editing the session.
        expected_conflict_rev: u64,
    },
    /// KDiff3 manual diff help: pin one line range per source so the planner
    /// must align them, then replan the file around that constraint.
    ConflictAddManualAlignment {
        repo_id: RepoId,
        path: RepoPath,
        alignment: gitcomet_core::merge::ManualAlignment,
        /// Resolver revision the pinned ranges were read from. Stale requests
        /// are rejected before replanning.
        expected_conflict_rev: u64,
    },
    /// Drop every manual alignment and replan from the automatic one.
    ConflictClearManualAlignments {
        repo_id: RepoId,
        path: RepoPath,
        expected_conflict_rev: u64,
    },
    /// Join: merge conflict blocks `region_index` and `region_index + 1`,
    /// absorbing the context between them into every side.
    ConflictJoinRegions {
        repo_id: RepoId,
        path: RepoPath,
        region_index: usize,
        /// Resolver revision captured when the menu entry was built. The
        /// reducer rejects stale actions atomically after region indices move.
        expected_conflict_rev: u64,
    },
    Stash {
        repo_id: RepoId,
        submission: super::StashSubmission,
    },
    ApplyStash {
        repo_id: RepoId,
        stash: crate::model::StashTarget,
    },
    PopStash {
        repo_id: RepoId,
        stash: crate::model::StashTarget,
    },
    DropStash {
        repo_id: RepoId,
        stash: crate::model::StashTarget,
    },
    /// `git stash branch`: branch `name` from where the stash was made,
    /// with the stash applied there and dropped.
    StashBranch {
        repo_id: RepoId,
        name: String,
        stash: crate::model::StashTarget,
    },
    Internal(InternalMsg),
}

#[derive(strum::IntoStaticStr)]
pub enum InternalMsg {
    AutoFetchUpdated {
        repo_id: RepoId,
        lifetime: crate::model::RepoLifetime,
        revision: u64,
        snapshot: crate::model::RepoAutoFetchState,
        result:
            Option<Arc<gitcomet_core::services::Result<gitcomet_core::services::CommandOutput>>>,
    },
    AutoFetchRefresh {
        repo_id: RepoId,
        lifetime: crate::model::RepoLifetime,
    },
    /// One batch of the tab sweep's reads; the reducer hands out the next.
    RepoTabsTracked(Vec<super::RepoTabTracking>),
    QuiesceRepository {
        common_dir: PathBuf,
        cancellation: gitcomet_core::services::CancellationToken,
        reply: std::sync::mpsc::Sender<()>,
    },
    RepositoryModeLoaded {
        repo_id: RepoId,
        result: Result<(RepositoryMode, Option<CommitId>), Error>,
    },
    BareConversionPreviewLoaded {
        repo_id: RepoId,
        result: Result<BareConversionPreview, Error>,
    },
    BareModeDisabled {
        common_dir: PathBuf,
        result: Result<BareModeDisabled, Error>,
    },
    AuthPromptValidated {
        generation: u64,
        result: gitcomet_core::auth::PassphraseValidation,
        auth: StagedGitAuth,
    },
    TagPushPreviewLoaded {
        repo_id: RepoId,
        mode: gitcomet_core::tag_push::TagPushMode,
        generation: u64,
        result: gitcomet_core::services::Result<gitcomet_core::tag_push::TagPushPreview>,
    },
    GitOperationStarted {
        repo_id: RepoId,
        operation_id: GitOperationId,
        label: String,
        context: Option<String>,
        time: SystemTime,
        /// Shown as a progress card while it runs.
        progress_lane: bool,
    },
    GitOperationEvent {
        repo_id: RepoId,
        operation_id: GitOperationId,
        event: GitOperationEvent,
    },
    /// Wraps the operation's ordinary completion so the command log and hook
    /// activity are reduced atomically and cannot produce duplicate notices.
    GitOperationFinished {
        repo_id: RepoId,
        operation_id: GitOperationId,
        outer_outcome: GitOperationOuterOutcome,
        duration: Duration,
        message: Box<InternalMsg>,
    },
    SessionPersistFailed {
        repo_id: Option<RepoId>,
        action: &'static str,
        error: String,
    },
    CloneRepoProgress {
        dest: Arc<PathBuf>,
        line: String,
    },
    CloneRepoFinished {
        request: CloneRequest,
        result: Result<CommandOutput, Error>,
    },
    RepoLoadFinished {
        repo_id: RepoId,
        load_epoch: crate::model::RepoLoadEpoch,
        message: Box<InternalMsg>,
    },
    RepoOpenedOk {
        repository_mode: RepositoryMode,
        head_commit: Option<CommitId>,
        preferences: Option<crate::model::RepositoryPreferencesSnapshot>,
        repo_id: RepoId,
        spec: RepoSpec,
        repo: Arc<dyn GitRepository>,
    },
    RepoMaintenanceChecked {
        repo_id: RepoId,
        needed: bool,
    },
    RepoOpenedErr {
        repo_id: RepoId,
        spec: RepoSpec,
        error: Error,
    },
    BranchesLoaded {
        repo_id: RepoId,
        result: Result<Vec<Branch>, Error>,
    },
    RemotesLoaded {
        repo_id: RepoId,
        result: Result<LoadedRemotes, Error>,
    },
    RemoteBranchesLoaded {
        repo_id: RepoId,
        result: Result<Vec<RemoteBranch>, Error>,
    },
    WorktreeStatusLoaded {
        repo_id: RepoId,
        result: Result<Vec<FileStatus>, Error>,
    },
    StagedStatusLoaded {
        repo_id: RepoId,
        result: Result<Vec<FileStatus>, Error>,
    },
    UncommittedLineStatsLoaded {
        repo_id: RepoId,
        generation: crate::model::LineStatsGeneration,
        result: Result<UncommittedLineStats, Error>,
        /// Present when the effect asked for large-file rows.
        large_files: Option<Result<gitcomet_core::large_files::UncommittedLargeFiles, Error>>,
    },
    StatusLoaded {
        repo_id: RepoId,
        result: Result<RepoStatus, Error>,
    },
    HeadBranchLoaded {
        repo_id: RepoId,
        result: Result<String, Error>,
    },
    UpstreamDivergenceLoaded {
        repo_id: RepoId,
        result: Result<Option<UpstreamDivergence>, Error>,
    },
    HeadTrackingLoaded {
        repo_id: RepoId,
        result: Result<gitcomet_core::domain::HeadTracking, Error>,
    },
    LogLoaded {
        repo_id: RepoId,
        seq: crate::model::LogLoadSeq,
        scope: LogScope,
        cursor: Option<LogCursor>,
        result: Result<gitcomet_core::services::HistoryReadResult, Error>,
    },
    /// A partially built log page, reported while the walk is still running so
    /// an author filter on a large repository shows what it has found instead
    /// of nothing. `commits` is the page so far — successive chunks are
    /// prefixes of each other — and `scanned` counts commits visited.
    LogChunkLoaded {
        repo_id: RepoId,
        seq: crate::model::LogLoadSeq,
        commits: Vec<Commit>,
        scanned: u64,
    },
    TagsLoaded {
        repo_id: RepoId,
        result: Result<Vec<Tag>, Error>,
    },
    RemoteTagsLoaded {
        repo_id: RepoId,
        result: Result<Vec<RemoteTag>, Error>,
    },
    StashesLoaded {
        repo_id: RepoId,
        result: Result<crate::model::LoadedStashes, Error>,
    },
    WorktreeOps {
        repo_id: RepoId,
        reply: crate::worktree_ops::WorktreeOpsReply,
    },
    ReflogLoaded {
        repo_id: RepoId,
        result: Result<Vec<ReflogEntry>, Error>,
    },
    CommitAuthorsLoaded {
        repo_id: RepoId,
        result: Result<gitcomet_core::commit_identity::CommitAuthors, Error>,
    },
    RecentCommitMessagesLoaded {
        repo_id: RepoId,
        request_rev: u64,
        result: Result<Vec<RecentCommitMessage>, Error>,
    },
    RebaseStateLoaded {
        repo_id: RepoId,
        result: Result<SequencerState, Error>,
    },
    InteractiveRebaseSetupLoaded {
        repo_id: RepoId,
        base: String,
        result: Result<Vec<InteractiveRebaseEntry>, Error>,
    },
    /// Repository-ordered selected commit ids with their full `%B` messages.
    /// `requested_ids` identifies the setup that launched the detached load
    /// so a late response cannot alter a newer selection.
    InteractiveCherryPickMessagesLoaded {
        repo_id: RepoId,
        requested_ids: Vec<String>,
        result: Result<Vec<(String, String)>, Error>,
    },
    MergeCommitMessageLoaded {
        repo_id: RepoId,
        result: Result<Option<String>, Error>,
    },
    /// The message git prepared for an uncommitted revert or applied change,
    /// offered as the commit box's starting text.
    CommitMessageSuggested {
        repo_id: RepoId,
        message: String,
    },
    /// An automatic commit consumed this suggestion. Clear only that message,
    /// preserving a newer suggestion or a draft the user has edited.
    CommitMessageSuggestionConsumed {
        repo_id: RepoId,
        message: String,
    },
    HoverCommitMessageLoaded {
        repo_id: RepoId,
        commit_id: CommitId,
        result: Result<String, Error>,
    },
    FileHistoryLoaded {
        request: crate::model::FileHistoryRequestId,
        repo_id: RepoId,
        path: PathBuf,
        /// The cursor the page was requested with: `None` for the first page,
        /// `Some` for a continuation to append to it.
        cursor: Option<LogCursor>,
        result: Result<Arc<LogPage>, Error>,
    },
    BlameLoaded {
        repo_id: RepoId,
        path: PathBuf,
        source: gitcomet_core::domain::BlameSource,
        result: Result<Vec<gitcomet_core::services::BlameLine>, Error>,
    },
    ConflictFileLoaded {
        request: crate::model::ConflictLoadRequestId,
        repo_id: RepoId,
        path: PathBuf,
        result: Box<Result<Option<crate::model::ConflictFile>, Error>>,
        conflict_session: Option<Box<ConflictSession>>,
    },
    WorktreesLoaded {
        repo_id: RepoId,
        read: WorktreeListRead,
        result: Result<Arc<Vec<Worktree>>, Error>,
    },
    WorktreeDirtyLoaded {
        repo_id: RepoId,
        scope: crate::model::WorktreeDirtyScope,
        result: Result<crate::model::WorktreeDirtyScan, Error>,
    },
    RefMetadataLoaded {
        repo_id: RepoId,
        result: Result<Arc<rustc_hash::FxHashMap<String, RefMetadata>>, Error>,
    },
    SubmodulesLoaded {
        repo_id: RepoId,
        result: Result<Vec<Submodule>, Error>,
    },
    LargeFileSupportLoaded {
        repo_id: RepoId,
        result: Result<gitcomet_core::large_files::LargeFileSupport, Error>,
    },
    GitFlow(super::GitFlowInternalMsg),
    LfsLocksLoaded {
        repo_id: RepoId,
        result: Result<Vec<gitcomet_core::large_files::LfsLock>, Error>,
    },
    AnnexWhereisLoaded {
        repo_id: RepoId,
        key: String,
        result: Result<gitcomet_core::large_files::AnnexWhereis, Error>,
    },
    AnnexUnusedLoaded {
        repo_id: RepoId,
        result: Result<gitcomet_core::large_files::AnnexUnused, Error>,
    },
    FileBrowserLoaded {
        cancellation: Option<gitcomet_core::services::CancellationToken>,
        repo_id: RepoId,
        source: FileSource,
        result: Result<Vec<FileEntry>, Error>,
    },
    SubmoduleTrustChecked {
        repo_id: RepoId,
        operation: crate::model::SubmoduleTrustPromptOperation,
        result: Result<SubmoduleTrustDecision, Error>,
    },
    CommitDetailsLoaded {
        repo_id: RepoId,
        commit_id: CommitId,
        result: Result<CommitDetails, Error>,
    },
    CommitSignaturesVerified {
        repo_id: RepoId,
        epoch: u64,
        batch: u64,
        result: Result<Vec<(CommitId, CommitSignature)>, Error>,
    },
    /// A [`Msg::RevealCommit`] reference resolved (or failed to).
    CommitRevealResolved {
        repo_id: RepoId,
        reference: CommitId,
        result: Result<CommitDetails, Error>,
    },
    /// A [`Msg::ResolveCommitLookup`] reference resolved (or failed to).
    CommitLookupResolved {
        repo_id: RepoId,
        reference: CommitId,
        /// The `Effect::ResolveCommitLookup` request this answers; a reply that
        /// lost a race against a newer lookup is dropped.
        request: u64,
        purpose: crate::model::CommitLookupPurpose,
        result: Result<Commit, Error>,
    },
    RangeFilesLoaded {
        repo_id: RepoId,
        from: CommitId,
        /// `None` when the tip is the working tree.
        to: Option<CommitId>,
        /// The `Effect::LoadRangeFiles` request this answers.
        request: u64,
        result: Result<gitcomet_core::services::Comparison, Error>,
    },
    SquashMessagePreviewLoaded {
        repo_id: RepoId,
        oldest: CommitId,
        head: CommitId,
        result: Result<String, Error>,
    },
    SquashRebaseSetupLoaded {
        repo_id: RepoId,
        base: String,
        actual_head: CommitId,
        selected_ids: Vec<CommitId>,
        reword_id: CommitId,
        message: String,
        count: usize,
        result: Result<Vec<InteractiveRebaseEntry>, Error>,
    },
    DiffLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        result: Result<Diff, Error>,
    },
    DiffFileLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        result: Result<Option<FileDiffText>, Error>,
    },
    TextAttributesLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        result: Result<gitcomet_core::text_format::TextAttributes, Error>,
    },
    DiffPreviewTextFileLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        side: DiffPreviewTextSide,
        result: Result<Option<DiffPreviewTextFile>, Error>,
    },
    SubmoduleSummaryLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        result: Result<SubmoduleDiffSummary, Error>,
    },
    InlineSubmoduleDiffLoaded {
        repo_id: RepoId,
        inline_rev: u64,
        target: DiffTarget,
        result: Result<Diff, Error>,
    },
    InlineSubmoduleDiffFileLoaded {
        repo_id: RepoId,
        inline_rev: u64,
        target: DiffTarget,
        result: Result<Option<FileDiffText>, Error>,
    },
    InlineSubmoduleDiffFileImageLoaded {
        repo_id: RepoId,
        inline_rev: u64,
        target: DiffTarget,
        result: Result<Option<FileDiffImage>, Error>,
    },
    DiffFileImageLoaded {
        repo_id: RepoId,
        target: DiffTarget,
        result: Result<Option<FileDiffImage>, Error>,
    },
    RepoActionFinished {
        repo_id: RepoId,
        action: RepoActionKind,
        result: Result<(), Error>,
    },
    /// What a discard or update did to submodule checkouts, sent before the
    /// action finishes.
    SubmoduleCheckoutReported {
        repo_id: RepoId,
        report: gitcomet_core::submodule_checkout::SubmoduleCheckoutReport,
    },
    /// Submodules that followed (or could not follow) their moved pointer
    /// after a checkout, pull, hard reset or stash apply.
    SubmodulePointersFollowed {
        repo_id: RepoId,
        report: gitcomet_core::submodule_checkout::SubmoduleFollowReport,
    },
    /// Carries the affected paths so the reducer can retire their status diffs
    /// only after a successful stage, unstage, or discard.
    RepoPathsActionFinished {
        repo_id: RepoId,
        action: RepoActionKind,
        paths: RepoPathList,
        result: Result<(), Error>,
    },
    /// The action ran into an existing branch; open the collision prompt.
    BranchAlreadyExists {
        action: RepoActionKind,
        prompt: BranchExistsPromptState,
    },
    /// `git branch -d` refused `name` because it is not fully merged.
    BranchNotFullyMerged {
        repo_id: RepoId,
        name: String,
    },
    /// The action was carried out in (or redirected to) another worktree that
    /// has the branch checked out; on success that worktree is opened.
    RepoActionFinishedInWorktree {
        repo_id: RepoId,
        action: RepoActionKind,
        worktree_path: PathBuf,
        result: Result<(), Error>,
    },
    CommitFinished {
        repo_id: RepoId,
        request: CommitRequest,
        /// What the commit shelved first; a sign-in retry shelves it again.
        shelve: Option<SubmoduleShelve>,
        result: Result<CommitOperationOutcome, Error>,
    },
    /// A linked commit's parent recorded, or recorded again, its submodule.
    SubmoduleRecorded {
        repo_id: RepoId,
        result: Result<CommitOperationOutcome, Error>,
    },
    SafePushAfterCommitFinished {
        repo_id: RepoId,
        context: SafePushAfterCommitContext,
        auth: Option<StagedGitAuth>,
        result: Result<SafePushAfterCommitDecision, Error>,
    },
    RepoCommandFinished {
        repo_id: RepoId,
        command: RepoCommandKind,
        result: Result<CommandOutput, Error>,
    },
}

impl From<InternalMsg> for Msg {
    fn from(value: InternalMsg) -> Self {
        Self::Internal(value)
    }
}

/// Bytes for a file write or a patch, already in the file's encoding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ContentBytes(std::sync::Arc<[u8]>);

impl ContentBytes {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> std::sync::Arc<[u8]> {
        self.0
    }

    /// Nothing but whitespace.
    pub fn is_blank(&self) -> bool {
        self.0.iter().all(u8::is_ascii_whitespace)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl PartialEq<str> for ContentBytes {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl From<String> for ContentBytes {
    fn from(text: String) -> Self {
        Self(std::sync::Arc::from(text.into_bytes()))
    }
}

impl From<&str> for ContentBytes {
    fn from(text: &str) -> Self {
        Self(std::sync::Arc::from(text.as_bytes()))
    }
}

impl From<Vec<u8>> for ContentBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(std::sync::Arc::from(bytes))
    }
}

impl From<std::sync::Arc<[u8]>> for ContentBytes {
    fn from(bytes: std::sync::Arc<[u8]>) -> Self {
        Self(bytes)
    }
}

#[cfg(test)]
mod tests;
