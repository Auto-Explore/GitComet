//! App-wide state: settings, prompts, and notifications.

use super::{
    CloneOpState, CloneRequest, CommitRequest, DiffSelectionMode, NAV_HISTORY_CAP, NavRequestId,
    NavigationResult, NavigationTarget, NavigationVisit, NavigationVisitKind, RepoId, RepoState,
};
use crate::msg::RepoCommandKind;
use gitcomet_core::domain::SignatureFormats;
use gitcomet_core::process::GitRuntimeState;
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::{
    CancellationToken, HistoryRefFilter, PullFetchScope, SafePushAfterCommitContext,
    SubmoduleTrustTarget,
};
use gitcomet_core::signing_tools::SigningToolsState;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SidebarMode {
    #[default]
    Branches,
    Files,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum GitLogTagFetchMode {
    #[default]
    OnRepositoryActivation,
    Disabled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitLogSettings {
    pub show_history_tags: bool,
    pub tag_fetch_mode: GitLogTagFetchMode,
    /// Escape hatch: a misconfigured `gpg.program` or a wedged `gpg-agent`
    /// would otherwise slow every history page with no way to turn it off.
    pub verify_commit_signatures: bool,
}

impl Default for GitLogSettings {
    fn default() -> Self {
        Self {
            show_history_tags: true,
            tag_fetch_mode: GitLogTagFetchMode::OnRepositoryActivation,
            verify_commit_signatures: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitActivityAutoOpen {
    #[default]
    OnStart,
    OnFailure,
    Never,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum DefaultTagType {
    #[default]
    Lightweight,
    Annotated,
}

impl GitLogSettings {
    pub fn auto_fetch_tags_on_repo_activation(self) -> bool {
        matches!(
            self.tag_fetch_mode,
            GitLogTagFetchMode::OnRepositoryActivation
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RemoteSettings {
    pub prune_deleted_remote_branches_on_fetch: bool,
    pub auto_fetch: super::AutoFetchSettings,
    pub pull_fetch_scope: PullFetchScope,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            prune_deleted_remote_branches_on_fetch: true,
            auto_fetch: super::AutoFetchSettings::default(),
            pull_fetch_scope: PullFetchScope::UpstreamBranch,
        }
    }
}

/// How GitComet treats Git LFS and git-annex repositories.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LargeFileSettings {
    /// Hide `git-annex` and `synced/*` branches from branch lists.
    pub hide_annex_refs: bool,
    /// On an adjusted branch, Pull and Push run `git annex pull` / `push`:
    /// a plain merge into an adjusted branch is git-annex's documented footgun.
    pub annex_pull_push: bool,
    /// Annex pull, push and sync also move annexed content.
    pub annex_sync_content: bool,
}

impl Default for LargeFileSettings {
    fn default() -> Self {
        Self {
            hide_annex_refs: true,
            annex_pull_push: true,
            annex_sync_content: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MaintenanceSettings {
    /// Check daily whether a repository needs maintenance, and offer to run it.
    pub recommend: bool,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self { recommend: true }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SubmoduleSettings {
    /// After a checkout, pull, hard reset or stash apply moves a first-level
    /// submodule's recorded commit, check the submodule out there too when it
    /// was in sync before. Git's own `submodule.recurse` takes precedence.
    pub follow_pointers: bool,
}

impl Default for SubmoduleSettings {
    fn default() -> Self {
        Self {
            follow_pointers: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileBrowserSettings {
    /// Active file browsing follows the selected history row.
    pub follow_selected_commit: bool,
}

impl Default for FileBrowserSettings {
    fn default() -> Self {
        Self {
            follow_selected_commit: true,
        }
    }
}

// ── App state ───────────────────────────────────────────────────

/// A snapshot can observe its restore being cancelled, while only the request owner can cancel it.
#[derive(Clone, Debug)]
pub struct NavigationPublication(pub(crate) CancellationToken);

#[derive(Clone, Debug, Default)]
pub struct AppState {
    pub filesystem: FilesystemState,
    pub worktree_removals: super::WorktreeRemovals,
    /// Recent failed opens remain observable after their provisional tab is removed.
    pub repository_open_failures:
        std::collections::BTreeMap<PathBuf, (gitcomet_core::filesystem::OperationId, String)>,
    pub repos: Vec<RepoState>,
    /// Advances when tabs enter, leave or change order. Backend bindings
    /// can change separately, without changing the user-visible tab list.
    pub repo_tabs_rev: u64,
    pub active_repo: Option<RepoId>,
    pub repo_tab_mode: super::RepoTabMode,
    pub diff_selection_mode: DiffSelectionMode,
    /// The latest window acknowledgement and its position in the visit journal.
    pub nav_ack: Option<NavRequestId>,
    pub nav_ack_through: u64,
    /// Highest window input processed, including receipts aged out of the journal.
    pub nav_input_ack: Option<super::NavInputId>,
    /// Highest deliberate public input reduced in this publication, including no-ops.
    pub nav_dispatch_ack: u64,
    pub nav_result: Option<NavigationResult>,
    /// Each snapshot of an applied restore retains its own request's publication guard.
    pub nav_publication: Option<NavigationPublication>,
    pub nav_visit_seq: u64,
    /// The last deliberate visit, excluding passive window input receipts.
    pub nav_last_store_visit: u64,
    pub nav_visits: Arc<Vec<NavigationVisit>>,
    /// Unacknowledged open failures, shared by snapshots until they change.
    /// Window routing releases its reservations before acknowledging these.
    pub repo_open_failures: Arc<FxHashMap<PathBuf, u64>>,
    /// Store-wide sequence; acknowledgements must not reset retry baselines.
    pub repo_open_failure_revision: u64,
    pub tab_sweep: super::TabSweep,
    pub clone: Option<CloneOpState>,
    /// Notifications the window has not acknowledged yet
    /// (`Msg::AcknowledgeNotifications`).
    pub notifications: Vec<AppNotification>,
    /// Number pushed, including notifications already acknowledged and dropped.
    pub notifications_seq: u64,
    pub auth_prompt: Option<AuthPromptState>,
    /// Every new authentication request has a distinct identity, including
    /// repeated requests for the same key and operation.
    pub auth_prompt_generation: u64,
    /// Cancels local key validation; submitted secrets live only in its effect.
    pub auth_validation_cancellation: Option<gitcomet_core::services::CancellationToken>,
    pub branch_exists_prompt: Option<BranchExistsPromptState>,
    /// One offer per refused branch; a repeated refusal replaces its entry.
    pub force_delete_branch_prompts: Vec<ForceDeleteBranchPrompt>,
    /// Every force-delete prompt has a distinct generation, so a refusal that
    /// repeats the last one is still a new prompt.
    pub force_delete_branch_prompt_generation: u64,
    /// One offer per refused worktree; a repeated refusal replaces its entry.
    pub force_remove_worktree_prompts: Vec<ForceRemoveWorktreePrompt>,
    /// Every force prompt has a distinct generation, so a refusal that
    /// repeats the last one is still a new prompt.
    pub force_remove_worktree_prompt_generation: u64,
    pub unpushed_submodules_prompt: Option<UnpushedSubmodulesPrompt>,
    pub unpushed_submodules_prompt_generation: u64,
    pub submodule_push_override: Option<SubmodulePushOverride>,
    /// The linked commit in progress; one at a time.
    pub linked_commit: Option<super::LinkedCommit>,
    pub linked_push_prompt: Option<super::LinkedPushPrompt>,
    pub linked_push_prompt_generation: u64,
    pub submodule_checkout_prompt: Option<SubmoduleCheckoutPrompt>,
    pub submodule_checkout_prompt_generation: u64,
    pub submodule_settings: SubmoduleSettings,
    pub submodule_trust_prompt: Option<SubmoduleTrustPromptState>,
    /// A submodule trust check is running in the background. Set the moment the
    /// add/update/load is triggered and cleared when the check resolves, so the
    /// UI can show a pending/spinner state instead of a dead gap before the
    /// trust dialog (or a silent proceed) appears.
    pub submodule_trust_check_pending: Option<SubmoduleTrustCheckState>,
    pub git_runtime: GitRuntimeState,
    /// The signature verifiers Git can run. Formats without one are not verified.
    pub signing_tools: SigningToolsState,
    /// Whether Git can run `git lfs` / `git annex`; gates their commands.
    pub large_file_tools: gitcomet_core::large_file_tools::LargeFileToolsState,
    pub large_file_settings: LargeFileSettings,
    pub remote_url_policy: RemoteUrlPolicy,
    pub git_log_settings: GitLogSettings,
    /// A product chooses the commit identity when a commit is scheduled, so
    /// what Git itself would record is neither loaded nor shown.
    pub commit_identity_resolver_installed: bool,
    /// Ref namespaces every all-branches walk leaves out, resolved from
    /// [`HiddenRefSettings`] against the product's presets.
    pub history_hidden_refs: HistoryRefFilter,
    pub remote_settings: RemoteSettings,
    pub maintenance_settings: MaintenanceSettings,
    pub file_browser_settings: FileBrowserSettings,
    pub sidebar_mode: SidebarMode,
    pub default_tag_type: DefaultTagType,
    /// Outstanding [`WatchLease`](crate::store::WatchLease)s per open
    /// repository. A leased repository keeps its file watcher running while
    /// it is not the active one (a hosted view of a linked worktree, say).
    pub watch_leases: Arc<FxHashMap<RepoId, u32>>,
    /// Leases for linked worktrees, scoped to the owning repository lifetime.
    pub worktree_watch_leases: Arc<FxHashMap<(RepoId, u64, std::path::PathBuf), u32>>,
    /// Rows for the tabs without a live repository, and the batch fetch.
    pub workspace_overview: crate::workspace_overview::WorkspaceOverviewState,
}

impl AppState {
    pub(crate) fn bump_repo_tabs_rev(&mut self) {
        self.repo_tabs_rev = self.repo_tabs_rev.wrapping_add(1);
    }

    pub fn navigation_publication_cancelled(&self) -> bool {
        self.nav_publication
            .as_ref()
            .is_some_and(|publication| publication.0.is_cancelled())
    }

    /// `target` as that repository's History holds it now, while it can show it.
    pub(crate) fn navigation_target(
        &self,
        repo_id: RepoId,
        lifetime: u64,
        target: NavigationTarget,
    ) -> Option<NavigationTarget> {
        let repo = self
            .repos
            .iter()
            .find(|repo| repo.id == repo_id && repo.lifetime() == lifetime)?;
        let target = target.followed_in(repo);
        target.available_in(repo).then_some(target)
    }

    pub fn nav_visits_after(&self, after: u64) -> &[NavigationVisit] {
        super::feedback_after(&self.nav_visits, self.nav_visit_seq, after)
    }

    pub(crate) fn record_nav_visit(&mut self, kind: NavigationVisitKind) {
        let Some(repo) = self
            .repos
            .iter()
            .find(|repo| Some(repo.id) == self.active_repo)
        else {
            return;
        };
        self.push_nav_visit(
            repo.id,
            repo.lifetime(),
            repo.navigation.history_entry(),
            kind,
        );
        self.mark_deliberate_visit();
    }

    pub(crate) fn mark_deliberate_visit(&mut self) {
        self.nav_last_store_visit = self.nav_visit_seq;
        self.nav_publication = None;
    }

    pub(crate) fn record_window_input(
        &mut self,
        input: super::NavInputId,
        repo_id: RepoId,
        lifetime: u64,
    ) {
        self.nav_input_ack = Some(self.nav_input_ack.map_or(input, |last| last.max(input)));
        let entry = self
            .repos
            .iter()
            .find(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
            .and_then(|repo| repo.navigation.history_entry());
        self.push_nav_visit(
            repo_id,
            lifetime,
            entry,
            NavigationVisitKind::WindowInput(input),
        );
    }

    fn push_nav_visit(
        &mut self,
        repo_id: RepoId,
        lifetime: u64,
        entry: Option<super::NavEntryId>,
        kind: NavigationVisitKind,
    ) {
        self.nav_visit_seq = self
            .nav_visit_seq
            .checked_add(1)
            .expect("navigation visit sequence exhausted");
        let visit = NavigationVisit {
            seq: self.nav_visit_seq,
            repo_id,
            lifetime,
            entry,
            kind,
        };
        let visits = Arc::make_mut(&mut self.nav_visits);
        if visits.len() == NAV_HISTORY_CAP {
            visits.remove(0);
        }
        visits.push(visit);
    }

    /// Deterministic fixture: tests opt into an available runtime without spawning Git.
    #[cfg(any(test, feature = "test-support", feature = "benchmarks"))]
    pub fn test_default() -> Self {
        Self {
            git_runtime: GitRuntimeState {
                preference: gitcomet_core::process::GitExecutablePreference::SystemPath,
                availability: gitcomet_core::process::GitExecutableAvailability::Available {
                    version_output: "git version 2.55.0 (test)".into(),
                },
            },
            ..Self::default()
        }
    }

    /// The folder name `repo_id`'s tab shows, for prompts and notices.
    pub fn repo_name(&self, repo_id: RepoId) -> Option<String> {
        let repo = self.repos.iter().find(|repo| repo.id == repo_id)?;
        let workdir = &repo.spec.workdir;
        Some(workdir.file_name().map_or_else(
            || workdir.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ))
    }

    /// Queues a notification for the window.
    pub fn push_notification(&mut self, notification: AppNotification) {
        self.notifications_seq = self.notifications_seq.wrapping_add(1);
        self.notifications.push(notification);
    }

    /// Notifications queued after notification number `seq`.
    pub fn notifications_after(&self, seq: u64) -> &[AppNotification] {
        super::feedback_after(&self.notifications, self.notifications_seq, seq)
    }

    /// Releases the notifications the window has shown, up to number
    /// `through_seq`.
    pub fn acknowledge_notifications(&mut self, through_seq: u64) {
        super::acknowledge_feedback(&mut self.notifications, self.notifications_seq, through_seq);
    }

    /// The signature formats to verify: none when the preference is off,
    /// otherwise those whose verifier was not found missing.
    pub fn signature_verification_formats(&self) -> SignatureFormats {
        if self.git_log_settings.verify_commit_signatures {
            self.signing_tools.usable_formats()
        } else {
            SignatureFormats::NONE
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FilesystemState {
    pub pending: std::collections::BTreeSet<gitcomet_core::filesystem::OperationId>,
    pub progress: Option<gitcomet_core::filesystem::Progress>,
    pub completed: std::collections::VecDeque<gitcomet_core::filesystem::OperationResult>,
    /// Local results arrive before the window broadcasts their paths to every store.
    pub(crate) awaiting_path_broadcast:
        rustc_hash::FxHashSet<gitcomet_core::filesystem::OperationId>,
    pub(crate) last_path_broadcast: Option<gitcomet_core::filesystem::OperationId>,
    pub undo_available: bool,
    pub redo_available: bool,
}

impl FilesystemState {
    pub(crate) fn path_changes_applied(
        &self,
        operation: gitcomet_core::filesystem::OperationId,
    ) -> bool {
        self.last_path_broadcast == Some(operation)
            || self.awaiting_path_broadcast.contains(&operation)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum BranchExistsPromptOperation {
    CreateBranch,
    CheckoutRemoteBranch { remote: String, branch: String },
    RenameBranch { old_name: String },
}

/// `git branch -d` refused a branch that is not fully merged.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ForceDeleteBranchPrompt {
    pub generation: u64,
    pub repo_id: RepoId,
    pub name: String,
}

/// A plain worktree removal Git refused for a reason `--force` overrides.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ForceRemoveWorktreePrompt {
    pub generation: u64,
    pub repo_id: RepoId,
    pub path: PathBuf,
    /// The local branch to delete once the worktree is gone.
    pub delete_branch: Option<String>,
    pub blocker: gitcomet_core::error::WorktreeRemovalBlocker,
}

/// A push stopped because its commits record submodule commits the
/// submodules' remotes do not have. Either answer runs `push` again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnpushedSubmodulesPrompt {
    pub generation: u64,
    pub repo_id: RepoId,
    pub pointers: Vec<gitcomet_core::domain::SubmodulePointer>,
    pub push: crate::msg::RepoCommandKind,
}

/// The push "Push anyway" started, which skips the unpushed-submodule check,
/// as does its sign-in retry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmodulePushOverride {
    pub repo_id: RepoId,
    pub push: crate::msg::RepoCommandKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnpushedSubmodulesAnswer {
    PushSubmodulesFirst,
    PushAnyway,
}

/// A submodule checkout the guard stopped: one answer runs `operation`
/// again with the policy the user picked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleCheckoutPrompt {
    pub generation: u64,
    pub repo_id: RepoId,
    pub operation: SubmoduleCheckoutOperation,
    pub risks: Vec<gitcomet_core::submodule_checkout::SubmoduleCheckoutRisk>,
}

/// What moves a first-level submodule's checkout to its pointer.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum SubmoduleCheckoutOperation {
    /// Discarding these paths in the parent restores a submodule pointer to
    /// `target`.
    Discard {
        paths: Vec<PathBuf>,
        target: gitcomet_core::submodule_checkout::DiscardTarget,
    },
    /// Checking a submodule out at the commit its parent records.
    UpdateToRecorded { path: PathBuf },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchExistsPromptState {
    pub repo_id: RepoId,
    pub name: String,
    pub target: String,
    pub operation: BranchExistsPromptOperation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthPromptKind {
    UsernamePassword,
    Passphrase,
    HostVerification,
}

impl AuthPromptKind {
    pub fn requires_username(self) -> bool {
        matches!(self, Self::UsernamePassword)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthRetryOperation {
    RepoCommand {
        repo_id: RepoId,
        command: RepoCommandKind,
    },
    SafePushAfterCommit {
        repo_id: RepoId,
        context: SafePushAfterCommitContext,
    },
    Commit {
        repo_id: RepoId,
        request: CommitRequest,
        shelve: Option<crate::model::SubmoduleShelve>,
    },
    Clone {
        request: CloneRequest,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthPromptState {
    pub generation: u64,
    pub challenge: Option<gitcomet_core::auth::AuthChallenge>,
    pub status: AuthPromptStatus,
    pub kind: AuthPromptKind,
    // What the failed command printed, kept when it explains the prompt
    // better than the challenge does: a remote's reason for a rejection.
    pub output: Option<String>,
    pub operation: AuthRetryOperation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthPromptStatus {
    AwaitingInput,
    Validating,
    Rejected { message: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SubmoduleTrustPromptOperation {
    Add {
        url: String,
        path: PathBuf,
        branch: Option<String>,
        name: Option<String>,
        force: bool,
    },
    Update,
    Load {
        path: PathBuf,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleTrustPromptState {
    pub repo_id: RepoId,
    pub operation: SubmoduleTrustPromptOperation,
    pub sources: Vec<SubmoduleTrustTarget>,
}

/// Which pending action a background trust check belongs to. Mirrors the
/// operation so the spinner's title matches the trust dialog that may follow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmoduleTrustCheckOperation {
    Add,
    Update,
    Load,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SubmoduleTrustCheckState {
    pub repo_id: RepoId,
    pub operation: SubmoduleTrustCheckOperation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppNotification {
    pub time: SystemTime,
    pub kind: AppNotificationKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppNotificationKind {
    Info,
    Success,
    Warning,
    Error,
}
