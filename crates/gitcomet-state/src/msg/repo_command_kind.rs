use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::git_flow::plan::WorktreeCleanup;
use gitcomet_core::repository_templates::{Template, TemplateFile};
use gitcomet_core::services::{
    ConflictSide, ForcePushLease, GitHooks, InteractiveRebaseEntry, MergeFastForward, PullMode,
    RemoteUrlKind, ResetMode, SafePushAfterCommitTarget, SubmoduleTrustTarget, WorktreeCheckout,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergetoolRequest {
    pub path: PathBuf,
    pub command: Option<std::sync::Arc<gitcomet_core::external_tool::MergetoolCommand>>,
}

/// How the command log and toasts name what a new worktree checks out.
pub(crate) fn worktree_checkout_label(checkout: &WorktreeCheckout) -> String {
    match checkout {
        WorktreeCheckout::Existing { reference } => reference.clone(),
        WorktreeCheckout::NewBranch { name, start: None } => format!("new branch {name}"),
        WorktreeCheckout::NewBranch {
            name,
            start: Some(start),
        } => format!("new branch {name} from {start}"),
        WorktreeCheckout::TrackRemote { name, upstream } => format!(
            "new branch {name} tracking {}/{}",
            upstream.remote, upstream.branch
        ),
    }
}

/// Commands for a named local branch and its upstream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchOp {
    SetUpstream { branch: String, upstream: Upstream },
    UnsetUpstream { branch: String },
    FastForward(gitcomet_core::branch_ops::FastForwardBranch),
    Push(gitcomet_core::branch_ops::PushBranchTo),
}

impl BranchOp {
    pub fn label(&self) -> &'static str {
        match self {
            Self::SetUpstream { .. } => "Set upstream",
            Self::UnsetUpstream { .. } => "Unset upstream",
            Self::FastForward(request) if request.fetch => "Fetch and fast-forward",
            Self::FastForward(_) => "Fast-forward",
            Self::Push(request) if request.partial() => "Push up to commit",
            Self::Push(_) => "Push branch",
        }
    }

    /// What the command log and toasts name.
    pub fn detail(&self) -> String {
        match self {
            Self::SetUpstream { branch, upstream } => {
                format!("{branch} → {}/{}", upstream.remote, upstream.branch)
            }
            Self::UnsetUpstream { branch } => branch.clone(),
            Self::FastForward(request) => format!(
                "{} ← {}/{}",
                request.branch, request.upstream.remote, request.upstream.branch
            ),
            Self::Push(request) => format!(
                "{} → {}/{}",
                if request.partial() {
                    request
                        .new_tip
                        .as_ref()
                        .get(..10)
                        .unwrap_or(request.new_tip.as_ref())
                } else {
                    request.local_branch.as_str()
                },
                request.remote,
                request.remote_branch
            ),
        }
    }

    pub(crate) fn fetches(&self) -> bool {
        matches!(self, Self::FastForward(request) if request.fetch)
    }
}

/// Where a command runs the unpushed-submodule check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SubmodulePushCheck {
    Unchecked,
    /// Before Git runs, on the commits HEAD would publish.
    Head,
    /// In the named push, on the selected commit and in the checkout that
    /// holds the branch.
    BranchPushStep,
    /// In the Git Flow runner's push step, on the branches it publishes.
    FlowPushStep,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RepoCommandKind {
    FetchAll,
    FetchRemote {
        remote: String,
    },
    /// Exactly these refspecs from one remote.
    FetchRefspecs {
        remote: String,
        refspecs: Vec<String>,
    },
    PruneMergedBranches,
    PruneLocalTags,
    /// `git maintenance run --auto`, started by the user.
    RunMaintenance,
    Pull {
        mode: PullMode,
    },
    PullBranch {
        remote: String,
        branch: String,
    },
    MergeRef {
        reference: String,
        fast_forward: MergeFastForward,
    },
    SquashRef {
        reference: String,
    },
    Push,
    PushWithTags {
        push: super::TagPushCommand,
    },
    PushAfterCommit {
        target: SafePushAfterCommitTarget,
        set_upstream: bool,
        hooks: GitHooks,
    },
    ForcePush,
    ForcePushWithLease {
        lease: ForcePushLease,
    },
    PushSetUpstream {
        remote: String,
        branch: String,
    },
    /// Pushes each submodule commit to its remote, then runs `then`, the
    /// push the unpushed-submodule check stopped.
    PushSubmodules {
        pointers: Vec<gitcomet_core::domain::SubmodulePointer>,
        then: Box<RepoCommandKind>,
    },
    DeleteRemoteBranch {
        remote: String,
        branch: String,
    },
    DeleteRemoteBranches {
        remote: String,
        branches: Vec<String>,
    },
    Reset {
        mode: ResetMode,
        target: String,
    },
    SquashCommits {
        oldest: CommitId,
        expected_head: CommitId,
        message: String,
        count: usize,
    },
    RewordCommit {
        request_id: crate::model::RewordRequestId,
        commit_id: CommitId,
        message: String,
        /// Whether the failure left the reword's rebase paused, as a signing
        /// failure at its reword step does: a retry then continues that
        /// rebase, which kept the new message. Otherwise it replays whole.
        /// Read from the repository after the failure, not guessed from
        /// which path the target should take.
        rebase_paused: bool,
        /// The reworded commit's new id once the command succeeded, so the
        /// selection can follow it.
        rewritten_id: Option<CommitId>,
    },
    Rebase {
        onto: String,
    },
    RebaseContinue,
    RebaseAbort,
    InteractiveRebase {
        base: String,
        /// True when the interactive-rebase editor was opened by the user;
        /// false for automated todo-list rebases (e.g. squashing history that
        /// doesn't include HEAD), which report as a plain "Rebase".
        interactive: bool,
    },
    InteractiveCherryPick {
        entries: Vec<InteractiveRebaseEntry>,
        /// False merges every pick into the index without committing.
        commit: bool,
    },
    CherryPick {
        commit_id: CommitId,
        commit: bool,
        /// Git's 1-based mainline parent for a single merge commit.
        mainline: Option<usize>,
        summary: String,
    },
    Revert {
        commit_id: CommitId,
        commit: bool,
        /// Git's 1-based mainline parent for a merge commit.
        mainline: Option<usize>,
        summary: String,
    },
    ApplyFileChange {
        target: gitcomet_core::domain::ApplyChangeTarget,
        commit: bool,
        commit_retry: Option<gitcomet_core::domain::ApplyFileChangeRetry>,
    },
    MergeAbort,
    CreateTag {
        name: String,
        target: String,
        message: Option<String>,
        annotated: bool,
    },
    DeleteTag {
        name: String,
    },
    PushTag {
        remote: String,
        name: String,
    },
    DeleteRemoteTag {
        remote: String,
        name: String,
    },
    AddRemote {
        name: String,
        url: String,
    },
    RemoveRemote {
        name: String,
    },
    SetRemoteUrl {
        name: String,
        url: String,
        kind: RemoteUrlKind,
    },
    CheckoutConflict {
        path: PathBuf,
        side: ConflictSide,
    },
    AcceptConflictDeletion {
        path: PathBuf,
    },
    CheckoutConflictBase {
        path: PathBuf,
    },
    LaunchMergetool {
        merge: MergetoolRequest,
    },
    SaveWorktreeFile {
        path: PathBuf,
        stage: bool,
    },
    AppendGitignorePatterns {
        patterns: Vec<String>,
    },
    AppendGitattributesRule {
        rule: String,
    },
    /// Names only; what the command did is in its output.
    AddRepositoryTemplates {
        gitignore: Vec<String>,
        gitattributes: Vec<String>,
    },
    ExportPatch {
        commit_ids: std::sync::Arc<[CommitId]>,
        dest: PathBuf,
    },
    ApplyPatch {
        patch: PathBuf,
    },
    AddWorktree {
        path: PathBuf,
        checkout: WorktreeCheckout,
        open_after: bool,
    },
    RemoveWorktree {
        path: PathBuf,
        delete_branch: Option<String>,
    },
    ForceRemoveWorktree {
        path: PathBuf,
        delete_branch: Option<String>,
    },
    AddSubmodule {
        url: String,
        path: PathBuf,
        branch: Option<String>,
        name: Option<String>,
        force: bool,
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    UpdateSubmodules {
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    LoadSubmodule {
        path: PathBuf,
        approved_sources: Vec<SubmoduleTrustTarget>,
    },
    ChangeSubmodulePointer {
        path: PathBuf,
        reference: String,
    },
    RemoveSubmodule {
        path: PathBuf,
    },
    StageHunk,
    UnstageHunk,
    ApplyWorktreePatch {
        reverse: bool,
    },
    /// A Git LFS or git-annex operation.
    LargeFile {
        command: gitcomet_core::large_files::LargeFileCommand,
    },
    GitFlow(super::GitFlowCommandKind),
    BranchOp(BranchOp),
}

impl RepoCommandKind {
    pub(crate) fn add_repository_templates(templates: &[Arc<Template>]) -> Self {
        let names = |file| {
            let chosen = templates.iter().filter(|template| template.file() == file);
            chosen.map(|template| template.name().to_owned()).collect()
        };
        Self::AddRepositoryTemplates {
            gitignore: names(TemplateFile::Gitignore),
            gitattributes: names(TemplateFile::Gitattributes),
        }
    }

    /// Whether it writes `.gitattributes` in the repository's root, which
    /// decides how files are read and whether large-file tools are in use.
    pub(crate) fn writes_root_attributes(&self) -> bool {
        match self {
            Self::AppendGitattributesRule { .. } => true,
            Self::AddRepositoryTemplates { gitattributes, .. } => !gitattributes.is_empty(),
            _ => false,
        }
    }

    /// Whether the push runs the unpushed-submodule check first, and where.
    pub(crate) fn submodule_push_check(&self) -> SubmodulePushCheck {
        use super::GitFlowCommandKind as Flow;
        match self {
            Self::Push
            | Self::PushWithTags { .. }
            | Self::PushAfterCommit { .. }
            | Self::ForcePush
            | Self::ForcePushWithLease { .. }
            | Self::PushSetUpstream { .. } => SubmodulePushCheck::Head,
            Self::BranchOp(BranchOp::Push(_)) => SubmodulePushCheck::BranchPushStep,
            Self::GitFlow(
                Flow::Start { .. }
                | Flow::Finish { .. }
                | Flow::Update { .. }
                | Flow::Integrate { .. }
                | Flow::Continue { .. }
                | Flow::RetryPush { .. },
            ) => SubmodulePushCheck::FlowPushStep,
            Self::GitFlow(
                Flow::SaveSettings { .. }
                | Flow::UseSharedSettings { .. }
                | Flow::SaveSharedFile
                | Flow::Abort
                | Flow::DiscardRecord
                | Flow::Undo,
            )
            | Self::BranchOp(
                BranchOp::FastForward(_)
                | BranchOp::SetUpstream { .. }
                | BranchOp::UnsetUpstream { .. },
            )
            | Self::FetchAll
            | Self::FetchRemote { .. }
            | Self::FetchRefspecs { .. }
            | Self::PruneMergedBranches
            | Self::PruneLocalTags
            | Self::RunMaintenance
            | Self::Pull { .. }
            | Self::PullBranch { .. }
            | Self::MergeRef { .. }
            | Self::SquashRef { .. }
            | Self::PushSubmodules { .. }
            | Self::DeleteRemoteBranch { .. }
            | Self::DeleteRemoteBranches { .. }
            | Self::Reset { .. }
            | Self::SquashCommits { .. }
            | Self::RewordCommit { .. }
            | Self::Rebase { .. }
            | Self::RebaseContinue
            | Self::RebaseAbort
            | Self::InteractiveRebase { .. }
            | Self::InteractiveCherryPick { .. }
            | Self::CherryPick { .. }
            | Self::Revert { .. }
            | Self::ApplyFileChange { .. }
            | Self::MergeAbort
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::PushTag { .. }
            | Self::DeleteRemoteTag { .. }
            | Self::AddRemote { .. }
            | Self::RemoveRemote { .. }
            | Self::SetRemoteUrl { .. }
            | Self::CheckoutConflict { .. }
            | Self::AcceptConflictDeletion { .. }
            | Self::CheckoutConflictBase { .. }
            | Self::LaunchMergetool { .. }
            | Self::SaveWorktreeFile { .. }
            | Self::AppendGitignorePatterns { .. }
            | Self::AppendGitattributesRule { .. }
            | Self::AddRepositoryTemplates { .. }
            | Self::ExportPatch { .. }
            | Self::ApplyPatch { .. }
            | Self::AddWorktree { .. }
            | Self::RemoveWorktree { .. }
            | Self::ForceRemoveWorktree { .. }
            | Self::AddSubmodule { .. }
            | Self::UpdateSubmodules { .. }
            | Self::LoadSubmodule { .. }
            | Self::ChangeSubmodulePointer { .. }
            | Self::RemoveSubmodule { .. }
            | Self::StageHunk
            | Self::UnstageHunk
            | Self::ApplyWorktreePatch { .. }
            | Self::LargeFile { .. } => SubmodulePushCheck::Unchecked,
        }
    }
    pub(crate) fn changes_tracking(&self) -> bool {
        self.blocks_auto_fetch()
            || matches!(
                self,
                Self::BranchOp(_)
                    | Self::MergeRef { .. }
                    | Self::SquashRef { .. }
                    | Self::Reset { .. }
                    | Self::SquashCommits { .. }
                    | Self::RewordCommit { .. }
                    | Self::Rebase { .. }
                    | Self::RebaseContinue
                    | Self::RebaseAbort
                    | Self::InteractiveRebase { .. }
                    | Self::InteractiveCherryPick { .. }
                    | Self::CherryPick { .. }
                    | Self::Revert { .. }
                    | Self::ApplyFileChange { commit: true, .. }
                    | Self::MergeAbort
                    | Self::LargeFile { .. }
            )
    }

    /// A fetch that reached every remote, so automatic fetch may count it.
    pub(crate) fn fetches_every_remote(&self) -> bool {
        matches!(self, Self::FetchAll)
    }

    pub(crate) fn blocks_auto_fetch(&self) -> bool {
        self.fetches_objects()
            || matches!(
                self,
                Self::RunMaintenance
                    | Self::PruneLocalTags
                    | Self::Push
                    | Self::PushWithTags { .. }
                    | Self::PushAfterCommit { .. }
                    | Self::ForcePush
                    | Self::ForcePushWithLease { .. }
                    | Self::PushSetUpstream { .. }
                    | Self::PushSubmodules { .. }
                    | Self::PushTag { .. }
                    | Self::DeleteRemoteTag { .. }
                    | Self::DeleteRemoteBranch { .. }
                    | Self::DeleteRemoteBranches { .. }
                    | Self::AddRemote { .. }
                    | Self::RemoveRemote { .. }
                    | Self::SetRemoteUrl { .. }
                    | Self::BranchOp(BranchOp::FastForward(_) | BranchOp::Push(_))
            )
            || matches!(self, Self::LargeFile { command } if command.pulls() || command.pushes())
    }

    pub fn repository_requirement(&self) -> gitcomet_core::domain::RepositoryRequirement {
        use gitcomet_core::domain::RepositoryRequirement::{Repository, WorkingTree};
        match self {
            Self::FetchAll
            | Self::FetchRemote { .. }
            | Self::FetchRefspecs { .. }
            | Self::PruneMergedBranches
            | Self::PruneLocalTags
            | Self::RunMaintenance
            | Self::Push
            | Self::PushWithTags { .. }
            | Self::PushAfterCommit { .. }
            | Self::ForcePush
            | Self::ForcePushWithLease { .. }
            | Self::PushSetUpstream { .. }
            | Self::DeleteRemoteBranch { .. }
            | Self::DeleteRemoteBranches { .. }
            | Self::SquashCommits { .. }
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::PushTag { .. }
            | Self::DeleteRemoteTag { .. }
            | Self::AddRemote { .. }
            | Self::RemoveRemote { .. }
            | Self::SetRemoteUrl { .. }
            | Self::ExportPatch { .. }
            | Self::AddWorktree { .. }
            | Self::RemoveWorktree { .. }
            | Self::ForceRemoveWorktree { .. }
            | Self::BranchOp(_) => Repository,
            Self::Reset { mode, .. } => match mode {
                ResetMode::Soft => Repository,
                ResetMode::Mixed | ResetMode::Hard => WorkingTree,
            },
            Self::LargeFile { command } => command.repository_requirement(),
            Self::Pull { .. }
            | Self::PullBranch { .. }
            | Self::MergeRef { .. }
            | Self::SquashRef { .. }
            | Self::Rebase { .. }
            | Self::RebaseContinue
            | Self::RebaseAbort
            | Self::InteractiveRebase { .. }
            | Self::RewordCommit { .. }
            | Self::InteractiveCherryPick { .. }
            | Self::CherryPick { .. }
            | Self::Revert { .. }
            | Self::ApplyFileChange { .. }
            | Self::MergeAbort
            | Self::CheckoutConflict { .. }
            | Self::AcceptConflictDeletion { .. }
            | Self::CheckoutConflictBase { .. }
            | Self::LaunchMergetool { .. }
            | Self::SaveWorktreeFile { .. }
            | Self::AppendGitignorePatterns { .. }
            | Self::AppendGitattributesRule { .. }
            | Self::AddRepositoryTemplates { .. }
            | Self::ApplyPatch { .. }
            | Self::AddSubmodule { .. }
            | Self::UpdateSubmodules { .. }
            | Self::LoadSubmodule { .. }
            | Self::ChangeSubmodulePointer { .. }
            | Self::RemoveSubmodule { .. }
            | Self::StageHunk
            | Self::UnstageHunk
            | Self::ApplyWorktreePatch { .. }
            | Self::PushSubmodules { .. }
            | Self::GitFlow(_) => WorkingTree,
        }
    }

    pub(crate) fn finished(
        self,
        repo_id: crate::model::RepoId,
        result: gitcomet_core::services::Result<gitcomet_core::services::CommandOutput>,
    ) -> super::InternalMsg {
        super::InternalMsg::RepoCommandFinished {
            repo_id,
            command: self,
            result,
        }
    }

    /// Whether the command can rewrite files in the checkout, so a file that
    /// changed under the view when it finished was GitComet's doing. Our own
    /// editor save is not here: the view recognizes those bytes itself.
    pub fn writes_worktree(&self) -> bool {
        match self {
            Self::Pull { .. }
            | Self::PullBranch { .. }
            | Self::MergeRef { .. }
            | Self::SquashRef { .. }
            | Self::Reset { .. }
            | Self::SquashCommits { .. }
            | Self::RewordCommit { .. }
            | Self::Rebase { .. }
            | Self::RebaseContinue
            | Self::RebaseAbort
            | Self::InteractiveRebase { .. }
            | Self::InteractiveCherryPick { .. }
            | Self::CherryPick { .. }
            | Self::Revert { .. }
            | Self::ApplyFileChange { .. }
            | Self::MergeAbort
            | Self::CheckoutConflict { .. }
            | Self::AcceptConflictDeletion { .. }
            | Self::CheckoutConflictBase { .. }
            | Self::LaunchMergetool { .. }
            | Self::AppendGitignorePatterns { .. }
            | Self::AppendGitattributesRule { .. }
            | Self::AddRepositoryTemplates { .. }
            | Self::ExportPatch { .. }
            | Self::ApplyPatch { .. }
            | Self::AddSubmodule { .. }
            | Self::UpdateSubmodules { .. }
            | Self::LoadSubmodule { .. }
            | Self::ChangeSubmodulePointer { .. }
            | Self::RemoveSubmodule { .. }
            | Self::ApplyWorktreePatch { .. } => true,
            Self::FetchAll
            | Self::FetchRemote { .. }
            | Self::FetchRefspecs { .. }
            | Self::PruneMergedBranches
            | Self::PruneLocalTags
            | Self::RunMaintenance
            | Self::Push
            | Self::PushWithTags { .. }
            | Self::PushAfterCommit { .. }
            | Self::ForcePush
            | Self::ForcePushWithLease { .. }
            | Self::PushSetUpstream { .. }
            | Self::PushSubmodules { .. }
            | Self::DeleteRemoteBranch { .. }
            | Self::DeleteRemoteBranches { .. }
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::PushTag { .. }
            | Self::DeleteRemoteTag { .. }
            | Self::AddRemote { .. }
            | Self::RemoveRemote { .. }
            | Self::SetRemoteUrl { .. }
            | Self::SaveWorktreeFile { .. }
            | Self::AddWorktree { .. }
            | Self::RemoveWorktree { .. }
            | Self::ForceRemoveWorktree { .. }
            | Self::StageHunk
            | Self::UnstageHunk
            | Self::BranchOp(_) => false,
            Self::LargeFile { command } => command.writes_worktree(),
            Self::GitFlow(command) => command.changes_head(),
        }
    }

    pub(crate) fn fast_forward_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::BranchOp(BranchOp::FastForward(request)) => request.expected_worktree.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn requires_exclusive_worktree_access(&self) -> bool {
        match self {
            Self::BranchOp(BranchOp::FastForward(_)) => true,
            Self::RemoveWorktree { .. } | Self::ForceRemoveWorktree { .. } => true,
            // Continue reads the remaining steps from disk after taking the gate.
            Self::GitFlow(super::GitFlowCommandKind::Continue { .. }) => true,
            Self::GitFlow(command) => command.worktree_cleanup().is_some(),
            _ => false,
        }
    }

    pub(crate) fn worktree_cleanup(&self, succeeded: bool) -> Option<WorktreeCleanup> {
        match self {
            Self::RemoveWorktree { path, .. } | Self::ForceRemoveWorktree { path, .. }
                if succeeded =>
            {
                Some(WorktreeCleanup::Removed(path.clone()))
            }
            Self::GitFlow(command) if succeeded || command.finished_locally().is_some() => {
                command.worktree_cleanup()
            }
            _ => None,
        }
    }

    /// The worktree this command opens as a tab once it succeeds.
    pub(crate) fn opens_worktree(&self) -> Option<&PathBuf> {
        match self {
            Self::AddWorktree {
                path,
                open_after: true,
                ..
            } => Some(path),
            Self::GitFlow(command) => command.opens_worktree(),
            _ => None,
        }
    }

    pub(crate) fn opens_worktree_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::AddWorktree {
                path,
                open_after: true,
                ..
            } => Some(path),
            Self::GitFlow(command) => command.opens_worktree_mut(),
            _ => None,
        }
    }

    /// Whether the command holds off prepared patch applies while it runs.
    /// Only commands that never write the index, the worktree, or what a
    /// prepared patch checks (attributes, `core.*`/`filter.*` config), and can
    /// wait minutes on the network or a credential prompt, let them through.
    pub(crate) fn holds_mutation_gate(&self) -> bool {
        match self {
            Self::FetchAll
            | Self::FetchRemote { .. }
            | Self::FetchRefspecs { .. }
            | Self::PruneMergedBranches
            | Self::Push
            | Self::PushWithTags { .. }
            | Self::PushAfterCommit { .. }
            | Self::ForcePush
            | Self::ForcePushWithLease { .. }
            | Self::PushSetUpstream { .. }
            | Self::PushSubmodules { .. }
            | Self::DeleteRemoteBranch { .. }
            | Self::DeleteRemoteBranches { .. }
            | Self::PushTag { .. }
            | Self::DeleteRemoteTag { .. }
            | Self::BranchOp(BranchOp::Push(_)) => false,
            Self::BranchOp(
                BranchOp::FastForward(_)
                | BranchOp::SetUpstream { .. }
                | BranchOp::UnsetUpstream { .. },
            )
            | Self::Pull { .. }
            | Self::PullBranch { .. }
            | Self::MergeRef { .. }
            | Self::SquashRef { .. }
            | Self::Reset { .. }
            | Self::SquashCommits { .. }
            | Self::RewordCommit { .. }
            | Self::Rebase { .. }
            | Self::RebaseContinue
            | Self::RebaseAbort
            | Self::InteractiveRebase { .. }
            | Self::InteractiveCherryPick { .. }
            | Self::CherryPick { .. }
            | Self::Revert { .. }
            | Self::ApplyFileChange { .. }
            | Self::MergeAbort
            | Self::CheckoutConflict { .. }
            | Self::AcceptConflictDeletion { .. }
            | Self::CheckoutConflictBase { .. }
            | Self::LaunchMergetool { .. }
            | Self::AppendGitignorePatterns { .. }
            | Self::AppendGitattributesRule { .. }
            | Self::AddRepositoryTemplates { .. }
            | Self::ExportPatch { .. }
            | Self::ApplyPatch { .. }
            | Self::AddSubmodule { .. }
            | Self::UpdateSubmodules { .. }
            | Self::LoadSubmodule { .. }
            | Self::ChangeSubmodulePointer { .. }
            | Self::RemoveSubmodule { .. }
            | Self::ApplyWorktreePatch { .. }
            | Self::PruneLocalTags
            | Self::RunMaintenance
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::AddRemote { .. }
            | Self::RemoveRemote { .. }
            | Self::SetRemoteUrl { .. }
            | Self::SaveWorktreeFile { .. }
            | Self::AddWorktree { .. }
            | Self::RemoveWorktree { .. }
            | Self::ForceRemoveWorktree { .. }
            | Self::StageHunk
            | Self::UnstageHunk
            | Self::LargeFile { .. }
            | Self::GitFlow(_) => true,
        }
    }

    /// Commands that fetch, and so may leave new packs or run a repack.
    pub(crate) fn fetches_objects(&self) -> bool {
        matches!(
            self,
            Self::FetchAll
                | Self::FetchRemote { .. }
                | Self::FetchRefspecs { .. }
                | Self::PruneMergedBranches
                | Self::Pull { .. }
                | Self::PullBranch { .. }
        ) || matches!(self, Self::BranchOp(op) if op.fetches())
    }

    /// Commands long enough to deserve a progress card with git's meters.
    pub(crate) fn shows_progress(&self) -> bool {
        self.fetches_objects() || matches!(self, Self::RunMaintenance)
    }

    pub(crate) fn hook_activity_label(&self) -> &'static str {
        match self {
            Self::FetchAll | Self::FetchRemote { .. } | Self::FetchRefspecs { .. } => "Fetch",
            Self::PruneMergedBranches => "Prune branches",
            Self::PruneLocalTags => "Prune tags",
            Self::RunMaintenance => "Maintenance",
            Self::Pull { .. } | Self::PullBranch { .. } => "Pull",
            Self::MergeRef { .. } => "Merge",
            Self::SquashRef { .. } | Self::SquashCommits { .. } => "Squash",
            Self::RewordCommit { .. } => "Edit commit message",
            Self::Push | Self::PushAfterCommit { .. } | Self::PushSubmodules { .. } => "Push",
            Self::PushWithTags { push } => push.request.mode.label(),
            Self::ForcePush | Self::ForcePushWithLease { .. } => "Force push",
            Self::PushSetUpstream { .. } => "Push and set upstream",
            Self::DeleteRemoteBranch { .. } | Self::DeleteRemoteBranches { .. } => {
                "Delete remote branch"
            }
            Self::Reset { .. } => "Reset",
            Self::Rebase { .. }
            | Self::RebaseContinue
            | Self::RebaseAbort
            | Self::InteractiveRebase { .. } => "Rebase",
            Self::InteractiveCherryPick { .. } | Self::CherryPick { .. } => "Cherry-pick",
            Self::Revert { .. } => "Revert",
            Self::ApplyFileChange { .. } => "Apply change",
            Self::MergeAbort => "Abort merge",
            Self::CreateTag { .. } => "Create tag",
            Self::DeleteTag { .. } => "Delete tag",
            Self::PushTag { .. } => "Push tag",
            Self::DeleteRemoteTag { .. } => "Delete remote tag",
            Self::AddRemote { .. } => "Add remote",
            Self::RemoveRemote { .. } => "Remove remote",
            Self::SetRemoteUrl { .. } => "Set remote URL",
            Self::CheckoutConflict { .. }
            | Self::CheckoutConflictBase { .. }
            | Self::AcceptConflictDeletion { .. } => "Resolve conflict",
            Self::LaunchMergetool { .. } => "Mergetool",
            Self::SaveWorktreeFile { .. } => "Save file",
            Self::AppendGitignorePatterns { .. } => "Update .gitignore",
            Self::AppendGitattributesRule { .. } => "Update .gitattributes",
            Self::AddRepositoryTemplates { .. } => "Add templates",
            Self::ExportPatch { .. } => "Export patch",
            Self::ApplyPatch { .. } => "Apply patch",
            Self::AddWorktree { .. } => "Add worktree",
            Self::RemoveWorktree { .. } | Self::ForceRemoveWorktree { .. } => "Remove worktree",
            Self::AddSubmodule { .. } => "Add submodule",
            Self::UpdateSubmodules { .. } => "Update submodules",
            Self::LoadSubmodule { .. } => "Load submodule",
            Self::ChangeSubmodulePointer { .. } => "Change submodule",
            Self::RemoveSubmodule { .. } => "Remove submodule",
            Self::StageHunk => "Stage hunk",
            Self::UnstageHunk => "Unstage hunk",
            Self::ApplyWorktreePatch { .. } => "Apply worktree patch",
            Self::LargeFile { command } => command.label(),
            Self::GitFlow(command) => command.label(),
            Self::BranchOp(op) => op.label(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RepoCommandKind;

    #[test]
    fn only_fetch_all_counts_as_fetching_every_remote() {
        assert!(RepoCommandKind::FetchAll.fetches_every_remote());
        assert!(
            !RepoCommandKind::FetchRemote {
                remote: "origin".to_string()
            }
            .fetches_every_remote()
        );
        assert!(
            !RepoCommandKind::FetchRefspecs {
                remote: "origin".to_string(),
                refspecs: vec!["refs/heads/main".to_string()],
            }
            .fetches_every_remote()
        );
    }
}
