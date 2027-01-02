use super::*;
use gitcomet_core::domain::{
    Branch, CommitDetails, CommitId, LogPage, ReflogEntry, RepoSpec, RepoStatus, StashEntry,
};
use gitcomet_core::error::{GitFailure, GitFailureId, WorktreeRemovalBlocker};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CommandOutput, MergeOptions, PullMode};
use gitcomet_state::model::Loadable;
use gitcomet_state::msg::{Msg, StoreEvent};
use rustc_hash::FxHashMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) fn click_debug_selector(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[derive(Clone)]
pub(super) struct TrackingRepo {
    spec: RepoSpec,
    branches: Arc<Mutex<Vec<String>>>,
    pub(super) remotes: Vec<gitcomet_core::domain::Remote>,
    current_branch: Arc<Mutex<String>>,
    worktrees: Arc<Mutex<Vec<gitcomet_core::domain::Worktree>>>,
    pub(super) stashes: Arc<Mutex<Vec<StashEntry>>>,
    create_attempts: Arc<Mutex<Vec<String>>>,
    actions: Arc<Mutex<Vec<String>>>,
    pub(super) wait_for_flow_cancellation: bool,
    unmerged_branches: Arc<Mutex<BTreeSet<String>>>,
    worktree_removal_blocker: Arc<Mutex<Option<WorktreeRemovalBlocker>>>,
}

impl TrackingRepo {
    pub(super) fn new(workdir: PathBuf) -> Self {
        Self {
            spec: RepoSpec { workdir },
            branches: Arc::new(Mutex::new(vec!["main".to_string()])),
            remotes: Vec::new(),
            current_branch: Arc::new(Mutex::new("main".to_string())),
            worktrees: Arc::new(Mutex::new(Vec::new())),
            stashes: Arc::default(),
            create_attempts: Arc::new(Mutex::new(Vec::new())),
            actions: Arc::new(Mutex::new(Vec::new())),
            wait_for_flow_cancellation: false,
            unmerged_branches: Arc::new(Mutex::new(BTreeSet::new())),
            worktree_removal_blocker: Arc::new(Mutex::new(None)),
        }
    }

    /// `branch -d` refuses it until it is force-deleted.
    pub(super) fn add_unmerged_branch(&self, name: &str) {
        self.add_branch(name);
        self.unmerged_branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name.to_string());
    }

    pub(super) fn block_worktree_removal(&self, blocker: WorktreeRemovalBlocker) {
        *self
            .worktree_removal_blocker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(blocker);
    }

    fn record(&self, action: String) {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(action);
    }

    pub(super) fn add_branch(&self, name: &str) {
        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !branches.iter().any(|branch| branch == name) {
            branches.push(name.to_string());
        }
    }

    pub(super) fn set_worktrees(&self, worktrees: Vec<gitcomet_core::domain::Worktree>) {
        *self
            .worktrees
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = worktrees;
    }

    fn create_attempts(&self) -> Vec<String> {
        self.create_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn actions(&self) -> Vec<String> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl GitRepository for TrackingRepo {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&gitcomet_core::domain::LogCursor>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        cancellation.check_cancelled()?;
        let result: Result<std::sync::Arc<LogPage>> = {
            Ok(std::sync::Arc::new(LogPage {
                commits: Vec::new(),
                next_cursor: None,
            }))
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn commit_details(&self, _id: &CommitId) -> Result<CommitDetails> {
        Err(Error::new(ErrorKind::Unsupported(
            "commit details are not needed in create-branch popover tests",
        )))
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        Ok(Vec::new())
    }

    // The view reports startup load errors, so a fake with no submodules must say so.
    fn list_submodules(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::Submodule>> {
        cancellation.check_cancelled()?;
        Ok(Vec::new())
    }

    fn current_branch(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<String> {
        cancellation.check_cancelled()?;
        let result: Result<String> = {
            Ok(self
                .current_branch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone())
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<Branch>> = {
            Ok(self
                .branches
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .cloned()
                .map(|name| Branch {
                    name,
                    target: CommitId("HEAD".into()),
                    upstream: None,
                    divergence: None,
                    publication: Default::default(),
                    committed_at: None,
                })
                .collect())
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn list_remotes(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::Remote>> {
        cancellation.check_cancelled()?;
        Ok(self.remotes.clone())
    }

    fn list_remote_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::RemoteBranch>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<gitcomet_core::domain::RemoteBranch>> = { Ok(Vec::new()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn status(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;
        let result: Result<RepoStatus> = { Ok(RepoStatus::default()) };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    fn diff_unified(&self, _target: &gitcomet_core::domain::DiffTarget) -> Result<String> {
        Err(Error::new(ErrorKind::Unsupported(
            "diffs are not needed in create-branch popover tests",
        )))
    }

    fn git_flow_inputs(
        &self,
        _cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<gitcomet_core::git_flow::inputs::GitFlowInputs> {
        Ok(Default::default())
    }

    fn fetch_refspecs_with_output(&self, remote: &str, specs: &[String]) -> Result<CommandOutput> {
        self.record(format!("fetch:{remote}:{}", specs.join(" ")));
        Ok(CommandOutput::empty_success("git fetch"))
    }

    fn git_flow_preflight(
        &self,
        checks: &[gitcomet_core::git_flow::preflight::FlowCheck],
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<gitcomet_core::git_flow::preflight::FlowPrediction>> {
        use gitcomet_core::git_flow::preflight::FlowPrediction;
        if self.wait_for_flow_cancellation {
            self.record(format!("check:{}", checks.len()));
            wait_until("preflight cancellation", || cancellation.is_cancelled());
            self.record("cancelled".into());
        }
        cancellation.check_cancelled()?;
        Ok(vec![FlowPrediction::Clean; checks.len()])
    }

    fn apply_git_flow_config(
        &self,
        edits: &[gitcomet_core::git_flow::settings::ConfigEdit],
    ) -> Result<()> {
        use gitcomet_core::git_flow::settings::ConfigEdit;
        let mut actions = self
            .actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for edit in edits {
            if let ConfigEdit::Set { key, value } = edit {
                actions.push(format!("config:{key}={value}"));
            }
        }
        Ok(())
    }

    fn create_branch(&self, name: &str, target: &CommitId) -> Result<()> {
        self.create_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("{name}@{}", target.as_ref()));
        if self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|branch| branch == name)
        {
            return Err(Error::new(ErrorKind::Git(GitFailure::new(
                "git branch",
                GitFailureId::BranchAlreadyExists,
                Some(128),
                Vec::new(),
                Vec::new(),
                Some(format!("a branch named '{name}' already exists")),
            ))));
        }

        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("create:{name}"));

        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !branches.iter().any(|branch| branch == name) {
            branches.push(name.to_string());
        }
        Ok(())
    }

    fn create_branch_force_and_checkout(&self, name: &str, _target: &CommitId) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("force-create-and-checkout:{name}"));

        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !branches.iter().any(|branch| branch == name) {
            branches.push(name.to_string());
        }
        *self
            .current_branch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = name.to_string();
        Ok(())
    }

    fn delete_branch(&self, name: &str) -> Result<()> {
        self.record(format!("delete-branch:{name}"));
        if self
            .unmerged_branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(name)
        {
            return Err(Error::new(ErrorKind::Git(GitFailure::new(
                "git branch -d",
                GitFailureId::BranchNotFullyMerged,
                Some(1),
                Vec::new(),
                Vec::new(),
                None,
            ))));
        }
        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        branches.retain(|branch| branch != name);
        Ok(())
    }

    fn delete_branch_force(&self, name: &str) -> Result<()> {
        self.record(format!("force-delete-branch:{name}"));
        self.unmerged_branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
        self.branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|branch| branch != name);
        Ok(())
    }

    fn checkout_branch(&self, name: &str) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("checkout:{name}"));
        *self
            .current_branch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = name.to_string();
        Ok(())
    }

    fn checkout_remote_branch(
        &self,
        remote: &str,
        branch: &str,
        local_branch: &str,
        mode: CheckoutRemoteBranchMode,
    ) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!(
                "checkout-remote:{remote}/{branch}:{local_branch}:{mode:?}"
            ));
        *self
            .current_branch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = local_branch.to_string();
        Ok(())
    }

    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        Ok(())
    }

    fn rename_branch(&self, old_name: &str, new_name: &str) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("rename:{old_name}:{new_name}"));
        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if branches.iter().any(|branch| branch == new_name) {
            return Err(Error::new(ErrorKind::Git(GitFailure::new(
                "git branch -m",
                GitFailureId::BranchAlreadyExists,
                Some(128),
                Vec::new(),
                Vec::new(),
                Some(format!("a branch named '{new_name}' already exists")),
            ))));
        }
        branches.retain(|branch| branch != old_name);
        branches.push(new_name.to_string());
        Ok(())
    }

    fn rename_branch_force(&self, old_name: &str, new_name: &str) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("rename-force:{old_name}:{new_name}"));
        let mut branches = self
            .branches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        branches.retain(|branch| branch != old_name && branch != new_name);
        branches.push(new_name.to_string());
        Ok(())
    }

    fn list_worktrees(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<gitcomet_core::domain::Worktree>> {
        cancellation.check_cancelled()?;
        let result: Result<Vec<gitcomet_core::domain::Worktree>> = {
            Ok(self
                .worktrees
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone())
        };
        let result = result?;
        cancellation.check_cancelled()?;
        Ok(result)
    }

    // Git refuses a plain removal while a blocker is set; labels match the backend's.
    fn remove_worktree_with_output(&self, path: &Path) -> Result<CommandOutput> {
        self.record(format!("remove:{}", path.display()));
        let label = format!("git worktree remove {}", path.display());
        let blocker = *self
            .worktree_removal_blocker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match blocker {
            Some(blocker) => Err(Error::new(ErrorKind::Git(GitFailure::new(
                label,
                GitFailureId::WorktreeRemovalBlocked(blocker),
                Some(128),
                Vec::new(),
                b"fatal: working trees containing submodules cannot be moved or removed".to_vec(),
                None,
            )))),
            None => Ok(CommandOutput::empty_success(label)),
        }
    }

    fn force_remove_worktree_with_output(&self, path: &Path) -> Result<CommandOutput> {
        self.record(format!("force-remove:{}", path.display()));
        Ok(CommandOutput::empty_success(format!(
            "git worktree remove --force {}",
            path.display()
        )))
    }

    fn interactive_cherry_pick_with_output(
        &self,
        entries: &[gitcomet_core::services::InteractiveRebaseEntry],
        commit: bool,
    ) -> Result<CommandOutput> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!(
                "interactive-cherry-pick:{}:commit={commit}",
                entries.len()
            ));
        Ok(CommandOutput::empty_success("git cherry-pick"))
    }

    fn stash_create(&self, message: &str, include_untracked: bool) -> Result<()> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("stash:{message}:{include_untracked}"));
        Ok(())
    }

    fn stash_list(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        cancellation.check_cancelled()?;
        Ok(self.stashes.lock().unwrap().clone())
    }

    fn stash_apply_on_new_branch(&self, name: &str, commit: &CommitId) -> Result<()> {
        self.record(format!("stash branch {name} {}", commit.as_ref()));
        Ok(())
    }

    fn stash_apply(&self, commit: &CommitId) -> Result<()> {
        self.record(format!("stash apply {}", commit.as_ref()));
        Ok(())
    }

    fn stash_drop(&self, index: usize) -> Result<()> {
        self.record(format!("stash drop {index}"));
        let mut stashes = self.stashes.lock().unwrap();
        stashes.retain(|entry| entry.index != index);
        for (index, entry) in stashes.iter_mut().enumerate() {
            entry.index = index;
        }
        Ok(())
    }

    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }

    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        Ok(())
    }

    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> Result<gitcomet_core::services::CommitOperationOutcome> {
        Ok(gitcomet_core::services::CommitOperationOutcome::default())
    }

    fn fetch_all(&self, _prune: bool) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git fetch --all"))
    }

    fn pull(
        &self,
        _mode: PullMode,
        _scope: gitcomet_core::services::PullFetchScope,
    ) -> Result<gitcomet_core::services::CommandOutput> {
        let result: Result<()> = { Ok(()) };
        result.map(|()| gitcomet_core::services::CommandOutput::empty_success("git pull"))
    }

    fn push_with_output(&self) -> Result<CommandOutput> {
        self.record("push".into());
        Ok(CommandOutput::empty_success("git push"))
    }

    fn push_head_with_output(
        &self,
        request: &gitcomet_core::branch_ops::PushHead,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "push-head:{}:{}/{}:{}:set={}:check-default={}",
            request.local_branch,
            request.destination.remote,
            request.destination.branch,
            request
                .local_head
                .as_ref()
                .map_or("current", |head| head.as_ref()),
            request.set_upstream,
            request.check_default_branch
        ));
        Ok(CommandOutput::empty_success("git push"))
    }

    fn push_with_tags(
        &self,
        request: &gitcomet_core::tag_push::TagPushRequest,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "push-tags:{}:{}/{}:{}:set={}:check-default={}",
            request.mode.flag(),
            request.remote,
            request.branch,
            request.head,
            request.set_upstream,
            request.check_default_branch
        ));
        Ok(CommandOutput::empty_success("git push"))
    }

    fn prepare_branch_fast_forward<'a>(
        &'a self,
        request: &'a gitcomet_core::branch_ops::FastForwardBranch,
    ) -> Result<gitcomet_core::services::PreparedFastForward<'a>> {
        Ok(Box::new(move || {
            self.record(format!(
                "fast-forward:{}:{}/{}:fetch={}",
                request.branch, request.upstream.remote, request.upstream.branch, request.fetch
            ));
            Ok(CommandOutput::empty_success("git update-ref"))
        }))
    }

    fn push_branch_to_with_output(
        &self,
        request: &gitcomet_core::branch_ops::PushBranchTo,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "push:{}:{}/{}:{}:check-default={}",
            request.local_branch,
            request.remote,
            request.remote_branch,
            request.new_tip.as_ref(),
            request.check_default_branch
        ));
        Ok(CommandOutput::empty_success("git push"))
    }

    fn pull_branch_with_output(&self, remote: &str, branch: &str) -> Result<CommandOutput> {
        self.record(format!("pull-branch:{remote}/{branch}"));
        Ok(CommandOutput::empty_success("git pull"))
    }

    fn run_large_file_command(
        &self,
        command: &gitcomet_core::large_files::LargeFileCommand,
    ) -> Result<CommandOutput> {
        if let gitcomet_core::large_files::LargeFileCommand::AnnexVerifyRemote { name, id } =
            command
        {
            self.record(format!("annex-verifyremote:{name}:{id}"));
        }
        Ok(CommandOutput::empty_success("git annex"))
    }

    fn merge_ref_with_output(
        &self,
        reference: &str,
        options: &MergeOptions,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "merge:{reference}:{}",
            options.fast_forward.git_flag()
        ));
        Ok(CommandOutput::empty_success("git merge"))
    }

    fn remove_remote_with_output(&self, name: &str) -> Result<CommandOutput> {
        self.record(format!("remove-remote:{name}"));
        Ok(CommandOutput::empty_success("git remote remove"))
    }

    fn set_upstream_branch_with_output(
        &self,
        branch: &str,
        upstream: &gitcomet_core::domain::Upstream,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "set-upstream:{branch}:{}/{}",
            upstream.remote, upstream.branch
        ));
        Ok(CommandOutput::empty_success("git branch --set-upstream-to"))
    }

    fn merge_abort_with_output(&self) -> Result<CommandOutput> {
        self.record("merge-abort".to_string());
        Ok(CommandOutput::empty_success("git merge --abort"))
    }

    fn rebase_abort_with_output(&self) -> Result<CommandOutput> {
        self.record("sequencer-abort".to_string());
        Ok(CommandOutput::empty_success("git rebase --abort"))
    }

    fn push_force_with_output(&self) -> Result<CommandOutput> {
        self.record("force-push".to_string());
        Ok(CommandOutput::empty_success("git push --force-with-lease"))
    }

    fn push_force_with_lease_with_output(
        &self,
        lease: &gitcomet_core::services::ForcePushLease,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "force-push:{}/{}:{}:check-default={}",
            lease.remote, lease.branch, lease.expected, lease.check_default_branch
        ));
        Ok(CommandOutput::empty_success(
            "git push --force-with-lease=…",
        ))
    }

    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
        _target: gitcomet_core::submodule_checkout::DiscardTarget,
    ) -> Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport> {
        Ok(Default::default())
    }

    fn create_tag_with_output(
        &self,
        name: &str,
        target: &str,
        _kind: &gitcomet_core::services::TagKind,
    ) -> Result<CommandOutput> {
        self.actions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("tag:{name}:{target}"));
        Ok(CommandOutput::empty_success(format!(
            "git tag {name} {target}"
        )))
    }
}

struct TrackingBackend {
    repo: Arc<TrackingRepo>,
}

impl GitBackend for TrackingBackend {
    fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        Ok(self.repo.clone())
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    tempfile::Builder::new()
        .prefix(&format!("gitcomet-ui-popover-{label}-"))
        .tempdir()
        .expect("test workdir to be created")
        .keep()
}

fn normalize_store_workdir(path: &Path) -> PathBuf {
    canonicalize_or_original(path.to_path_buf())
}

pub(super) fn wait_until(description: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if ready() {
            return;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for {description}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the refusal of `name` and returns the offer its toast shows.
fn wait_for_force_delete_offer(
    store: &AppStore,
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    name: &str,
) -> gitcomet_state::model::ForceDeleteBranchPrompt {
    wait_until("the force-delete offer", || {
        store
            .snapshot()
            .force_delete_branch_prompts
            .iter()
            .any(|prompt| prompt.name == name)
    });
    sync_force_delete_offers(view, cx)
        .into_iter()
        .find(|prompt| prompt.name == name)
        .expect("the offer is a toast")
}

/// Shows the store's state in the view and returns the offers drawn as toasts.
fn sync_force_delete_offers(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<gitcomet_state::model::ForceDeleteBranchPrompt> {
    use crate::view::toast_host::PromptToast;
    crate::view::test_support::redraw_from_store(view, cx);
    let offers = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .prompts_for_tests()
            .iter()
            .filter_map(|prompt| match prompt {
                PromptToast::ForceDeleteBranch(toast) => Some(toast.prompt.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    for offer in &offers {
        let card = format!("force_delete_branch_toast_{}", offer.generation);
        assert!(cx.debug_bounds(card.leak()).is_some(), "{offer:?} is drawn");
    }
    offers
}

fn click_force_delete_button(
    cx: &mut gpui::VisualTestContext,
    button: &str,
    offer: &gitcomet_state::model::ForceDeleteBranchPrompt,
) {
    let selector = format!("force_delete_branch_{button}_{}", offer.generation);
    click_debug_selector(cx, selector.leak());
}

fn forced_deletes(repo: &TrackingRepo) -> Vec<String> {
    repo.actions()
        .into_iter()
        .filter(|done| done.starts_with("force-delete-branch:"))
        .collect()
}

/// The refusal is recognised from repository state, so no message text is
/// read: the toast replaces the error, a cancel forces nothing, and the next
/// refusal asks again.
#[gpui::test]
fn unmerged_branch_offers_force_delete(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("force-delete-unmerged");
    repo.add_unmerged_branch("feature");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let delete = || {
        store.dispatch(Msg::DeleteBranch {
            repo_id,
            name: "feature".to_string(),
        })
    };

    delete();
    let first = wait_for_force_delete_offer(&store, &view, cx, "feature");
    cx.update(|_window, app| {
        let view = view.read(app);
        assert_eq!(
            view.popover_host.read(app).popover_kind_for_tests(),
            None,
            "the offer opens no dialog"
        );
        assert!(
            view.toast_host.read(app).error_notices().is_empty(),
            "the offer replaces the error"
        );
    });
    click_force_delete_button(cx, "cancel", &first);
    wait_until("the dismissal", || {
        store.snapshot().force_delete_branch_prompts.is_empty()
    });
    assert_eq!(sync_force_delete_offers(&view, cx), []);

    delete();
    let second = wait_for_force_delete_offer(&store, &view, cx, "feature");
    assert_ne!(first, second, "the next refusal asks again");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.handle_prompt_toast_action(
                crate::view::toast_host::PromptToastAction::ForceDeleteBranch(first),
                cx,
            );
        });
    });
    store.barrier_for_test().recv().unwrap();
    assert_eq!(
        store.snapshot().force_delete_branch_prompts,
        std::slice::from_ref(&second),
        "a delayed click on the earlier offer cannot answer its replacement"
    );
    assert!(forced_deletes(&repo).is_empty());
    click_force_delete_button(cx, "go", &second);
    wait_until("the forced delete", || !forced_deletes(&repo).is_empty());
    assert_eq!(
        forced_deletes(&repo),
        ["force-delete-branch:feature"],
        "only the confirmed offer forces"
    );
    wait_until("the answered offer to go", || {
        store.snapshot().force_delete_branch_prompts.is_empty()
    });
    assert_eq!(sync_force_delete_offers(&view, cx), []);
}

/// One slot used to hold the offer, so a second refusal dropped the first.
#[gpui::test]
fn two_refused_branches_each_keep_a_toast_that_acts_on_its_own_branch(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("force-delete-two");
    repo.add_unmerged_branch("one");
    repo.add_unmerged_branch("two");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    // One at a time: refusals of deletes sent together land in either order.
    let mut refuse = |name: &str| {
        store.dispatch(Msg::DeleteBranch {
            repo_id,
            name: name.to_string(),
        });
        wait_for_force_delete_offer(&store, &view, cx, name)
    };
    let one = refuse("one");
    let two = refuse("two");
    assert_eq!(
        sync_force_delete_offers(&view, cx),
        [one.clone(), two.clone()]
    );

    // The first toast's button, with the second toast below it.
    click_force_delete_button(cx, "go", &one);
    wait_until("the forced delete", || !forced_deletes(&repo).is_empty());
    wait_until("the answered offer to go", || {
        store.snapshot().force_delete_branch_prompts.len() == 1
    });
    assert_eq!(forced_deletes(&repo), ["force-delete-branch:one"]);
    assert_eq!(
        sync_force_delete_offers(&view, cx),
        std::slice::from_ref(&two),
        "the other branch's toast stays"
    );

    click_force_delete_button(cx, "cancel", &two);
    wait_until("the dismissal", || {
        store.snapshot().force_delete_branch_prompts.is_empty()
    });
    assert_eq!(sync_force_delete_offers(&view, cx), []);
    assert_eq!(forced_deletes(&repo), ["force-delete-branch:one"]);
}

fn wait_for_branch_exists_prompt(
    store: &AppStore,
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    wait_until("shared branch-exists prompt state", || {
        store.snapshot().branch_exists_prompt.is_some()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx)
        });
    });
    crate::view::test_support::redraw(cx);
    cx.update(|_window, app| {
        assert!(matches!(
            view.read(app).popover_host.read(app).popover,
            Some(PopoverKind::BranchExistsPrompt { .. })
        ));
    });
}

pub(super) fn create_tracking_store(
    label: &str,
) -> (
    AppStore,
    smol::channel::Receiver<StoreEvent>,
    Arc<TrackingRepo>,
    PathBuf,
) {
    let workdir = unique_temp_dir(label);
    let expected_workdir = normalize_store_workdir(&workdir);
    let repo = Arc::new(TrackingRepo::new(workdir.clone()));
    let (store, events) = AppStore::new_test(Arc::new(TrackingBackend {
        repo: Arc::clone(&repo),
    }));
    store.dispatch(Msg::OpenRepo(workdir.clone()));
    // Branches load after `open` turns Ready. The ref pickers index rows by
    // position (HEAD, then branches), so a view built before they land is
    // missing rows; slow CI runners (Windows) hit that.
    wait_until("tracked test repo to open and list branches", || {
        let snapshot = store.snapshot();
        snapshot
            .active_repo
            .and_then(|repo_id| {
                snapshot
                    .repos
                    .iter()
                    .find(|repo_state| repo_state.id == repo_id)
            })
            .is_some_and(|repo_state| {
                repo_state.spec.workdir == expected_workdir
                    && matches!(repo_state.open, Loadable::Ready(()))
                    && matches!(repo_state.branches, Loadable::Ready(_))
            })
    });
    (store, events, repo, workdir)
}

fn open_checkout_remote_collision_prompt(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    Arc<TrackingRepo>,
    AppStore,
) {
    let (store, events, repo, _workdir) = create_tracking_store("checkout-remote-branch-collision");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    wait_until("local branches to load", || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|state| state.id == repo_id)
            .is_some_and(|state| {
                matches!(
                    &state.branches,
                    Loadable::Ready(branches) if branches.iter().any(|branch| branch.name == "main")
                )
            })
    });

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CheckoutRemoteBranchPrompt {
                        repo_id,
                        remote: "origin".to_string(),
                        branch: "feature".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
                host.submit_checkout_remote_branch(cx);
                assert!(!host.is_open(), "an open dialog would hold back the prompt");
            });
        });
    });
    wait_for_branch_exists_prompt(&store, &view, cx);

    let kind = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        matches!(
            kind,
            Some(PopoverKind::BranchExistsPrompt {
                ref name,
                ref target,
                operation: BranchExistsPromptOperation::CheckoutRemoteBranch {
                    ref remote,
                    ref branch,
                },
                ..
            }) if remote == "origin"
                && branch == "feature"
                && name == "main"
                && target == "origin/feature"
        ),
        "expected the branch collision dialog, got {kind:?}"
    );
    assert!(repo.actions().is_empty());

    (view, cx, repo, store)
}

#[gpui::test]
fn checkout_remote_branch_collision_dialog_escape_cancels(cx: &mut gpui::TestAppContext) {
    let (view, cx, repo, store) = open_checkout_remote_collision_prompt(cx);

    assert!(
        cx.debug_bounds("branch_exists_cancel_hint").is_some(),
        "expected a visible Cancel action"
    );
    assert!(
        cx.debug_bounds("branch_exists_checkout_existing").is_some(),
        "expected a visible Checkout existing action"
    );
    assert!(
        cx.debug_bounds("branch_exists_overwrite").is_some(),
        "expected a visible Overwrite and checkout action"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    wait_until("branch collision prompt cancellation", || {
        store.snapshot().branch_exists_prompt.is_none()
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to dismiss the collision dialog");
    assert!(repo.actions().is_empty());
}

#[gpui::test]
fn checkout_remote_branch_collision_dialog_checks_out_existing_branch(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, repo, _store) = open_checkout_remote_collision_prompt(cx);

    click_debug_selector(cx, "branch_exists_checkout_existing");
    wait_until("existing branch checkout", || {
        repo.actions() == vec!["checkout:main".to_string()]
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected checkout to close the collision dialog");
}

#[gpui::test]
fn checkout_remote_branch_collision_dialog_overwrites_from_remote(cx: &mut gpui::TestAppContext) {
    let (view, cx, repo, _store) = open_checkout_remote_collision_prompt(cx);

    click_debug_selector(cx, "branch_exists_overwrite");
    wait_until("remote branch overwrite checkout", || {
        repo.actions() == vec!["checkout-remote:origin/feature:main:Overwrite".to_string()]
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected overwrite to close the collision dialog");
}

#[gpui::test]
fn create_branch_popover_escape_cancels(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-branch-escape");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    (PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    })
                    .invoked_by("create_branch_btn".into()),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("create_branch_btn"));
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to close create-branch popover");
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, None);
    });
    cx.update(|window, app| {
        let root = view.read(app);
        let main_focus = root
            .popover_host
            .read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .clone();
        assert!(
            main_focus.is_focused(window),
            "expected Escape to move focus away from the Branch button"
        );
    });
    assert!(
        repo.actions().is_empty(),
        "expected Escape to cancel without creating a branch"
    );
}

#[gpui::test]
fn changing_tabs_dismisses_branch_pickers_before_enter_can_target_another_repository(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _) = create_tracking_store("branch-tab-switch");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let initial = cx.update(|_, app| view.read(app).state.clone());
    for prompt in [
        PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Delete,
        },
        PopoverKind::CreateBranchFromRefPrompt {
            repo_id,
            target: "main".into(),
            source_selectable: true,
            name_prefix: String::new(),
        },
        PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt),
    ] {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                crate::view::test_support::push_test_state(view, initial.clone(), cx);
            })
        });
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.open_popover_centered(prompt.clone(), window, cx);
            })
        });
        cx.update(|_, app| assert!(view.read(app).popover_host.read(app).is_open()));
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                let mut state = (*initial).clone();
                let mut other = state.repos[0].clone();
                other.id = RepoId(repo_id.0 + 1);
                other.spec.workdir.push("other");
                state.active_repo = Some(other.id);
                state.repos.push(other);
                crate::view::test_support::push_test_state(view, Arc::new(state), cx);
            })
        });
        cx.update(|_, app| {
            assert!(
                !view.read(app).popover_host.read(app).is_open(),
                "{prompt:?}"
            )
        });
    }
    assert!(repo.actions().is_empty());
}

#[gpui::test]
fn create_branch_source_picker_preserves_focus_and_selects_on_completed_click(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, _repo, _workdir) = create_tracking_store("create-branch-source-click");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: true,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                let search = host
                    .branch_picker_search_input
                    .as_ref()
                    .expect("branch picker search input");
                // The prompt prefills the source ("HEAD"), which the picker
                // treats as a filter query; clear it so the whole ref list is
                // listed, like a user who types over the prefilled source.
                search.update(cx, |input, cx| input.set_text("", cx));
                let focus = search.read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let target = cx.debug_bounds("picker_prompt_item_1").unwrap().center();
    cx.simulate_mouse_move(target, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(target, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.create_branch_source_target, "HEAD");
        assert_window_focus(
            window,
            app,
            host.branch_picker_search_input
                .as_ref()
                .unwrap()
                .read(app)
                .focus_handle(),
            "a suggestion press must retain input focus until release",
        );
    });
    assert!(cx.debug_bounds("picker_prompt_item_1").is_some());
    let other_row = cx.debug_bounds("picker_prompt_item_0").unwrap().center();
    cx.simulate_mouse_move(
        other_row,
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        other_row,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(
            view.read(app)
                .popover_host
                .read(app)
                .create_branch_source_target,
            "HEAD"
        );
    });

    click_debug_selector(cx, "picker_prompt_item_1");

    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.create_branch_source_target, "refs/heads/main");
        assert_eq!(
            host.create_branch_prompt_repo_and_target(),
            Some((repo_id, "refs/heads/main".to_string())),
            "a tag named main must not change the selected start point"
        );
        assert_eq!(
            host.branch_picker_search_input
                .as_ref()
                .expect("branch picker search input")
                .read(app)
                .text(),
            "main"
        );
        assert_window_focus(
            window,
            app,
            host.create_branch_input.read(app).focus_handle(),
            "expected clicking a source branch to focus the new branch name",
        );
    });
}

#[gpui::test]
fn create_branch_source_picker_enter_selects_and_focuses_name(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("create-branch-source-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: true,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                let search = host
                    .branch_picker_search_input
                    .as_ref()
                    .expect("branch picker search input");
                search.update(cx, |input, cx| input.set_text("", cx));
                let focus = search.read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();

    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.create_branch_source_target, "refs/heads/main");
        assert_eq!(
            host.branch_picker_search_input
                .as_ref()
                .expect("branch picker search input")
                .read(app)
                .text(),
            "main"
        );
        assert_window_focus(
            window,
            app,
            host.create_branch_input.read(app).focus_handle(),
            "expected Enter on a source branch to focus the new branch name",
        );
    });
}

#[gpui::test]
fn worktree_ref_picker_click_selects_and_focuses_add(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("worktree-ref-click");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::Repo {
                        repo_id,
                        kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.worktree_new_branch_input
                    .update(cx, |input, cx| input.set_text("feature/worktree", cx));
                host.worktree_path_input
                    .update(cx, |input, cx| input.set_text("/tmp/worktree", cx));
                let search = host
                    .branch_picker_search_input
                    .as_ref()
                    .expect("branch picker search input");
                let focus = search.read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "picker_prompt_item_1");

    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.worktree_ref_source_target,
            WorktreeSource::local("main")
        );
        assert_eq!(
            host.branch_picker_search_input
                .as_ref()
                .expect("branch picker search input")
                .read(app)
                .text(),
            "main"
        );
        assert_window_focus(
            window,
            app,
            host.worktree_focus.submit.clone(),
            "expected clicking a worktree ref to focus Add",
        );
    });
}

#[gpui::test]
fn worktree_ref_picker_enter_selects_and_focuses_add(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("worktree-ref-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::Repo {
                        repo_id,
                        kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.worktree_new_branch_input
                    .update(cx, |input, cx| input.set_text("feature/worktree", cx));
                host.worktree_path_input
                    .update(cx, |input, cx| input.set_text("/tmp/worktree", cx));
                let search = host
                    .branch_picker_search_input
                    .as_ref()
                    .expect("branch picker search input");
                search.update(cx, |input, cx| input.set_text("", cx));
                let focus = search.read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();

    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            matches!(
                host.popover,
                Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                    ..
                })
            ),
            "expected selecting a worktree ref with Enter to keep the dialog open"
        );
        assert_eq!(
            host.worktree_ref_source_target,
            WorktreeSource::local("main")
        );
        assert_window_focus(
            window,
            app,
            host.worktree_focus.submit.clone(),
            "expected Enter on a worktree ref to focus Add",
        );
    });
}

#[gpui::test]
fn rename_branch_prompt_cancel_button_and_escape_close(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    let open_prompt =
        |window: &mut gpui::Window, app: &mut gpui::App, view: &Entity<GitCometView>| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        PopoverKind::RenameBranchPrompt {
                            repo_id: RepoId(1),
                            name: "feature/current".to_string(),
                            is_current_branch: true,
                        },
                        gpui::point(gpui::px(120.0), gpui::px(72.0)),
                        window,
                        cx,
                    );
                });
            });
        };

    cx.update(|window, app| open_prompt(window, app, &view));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        !cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
        "expected Escape to close rename-branch prompt"
    );

    cx.update(|window, app| open_prompt(window, app, &view));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    click_debug_selector(cx, "rename_branch_cancel_hint");
    assert!(
        !cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
        "expected clicking Cancel to close rename-branch prompt"
    );
}

#[gpui::test]
fn create_branch_popover_renders_shortcut_hints_and_separators(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("create-branch-shortcuts");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.debug_bounds("create_branch_from_ref_cancel_hint")
        .expect("expected create-branch Cancel shortcut hint");
    cx.debug_bounds("create_branch_from_ref_go_hint")
        .expect("expected create-branch Create shortcut hint");
    cx.debug_bounds("create_branch_from_ref_cancel_end_slot_separator")
        .expect("expected create-branch Cancel shortcut separator");
    cx.debug_bounds("create_branch_from_ref_go_end_slot_separator")
        .expect("expected create-branch Create shortcut separator");
}

#[gpui::test]
fn create_branch_from_ref_popover_tabs_to_checkout_and_wraps(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id: RepoId(1),
                        target: "main".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("feature", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_input.read(app).focus_handle(),
            "expected create-branch-from-ref to focus the name input first",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_from_ref_checkout_focus_handle.clone(),
            "expected Tab to move from the name input to Checkout",
        );
    });

    simulate_key_press(cx, "space");
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert!(
            !host.create_branch_checkout_enabled,
            "expected Space to toggle Checkout off"
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_from_ref_focus.cancel.clone(),
            "expected Tab to move from Checkout to Cancel",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_from_ref_focus.submit.clone(),
            "expected Tab to move from Cancel to Create",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_input.read(app).focus_handle(),
            "expected Tab to wrap from Create back to the name input",
        );
    });

    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.create_branch_from_ref_focus.submit.clone(),
            "expected Shift-Tab to wrap from the name input back to Create",
        );
    });
}

#[gpui::test]
fn create_branch_popover_enter_creates_and_closes(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-branch-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    (PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    })
                    .invoked_by("create_branch_btn".into()),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("create_branch_btn"));
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("feature", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Enter to close create-branch popover");
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, None);
    });

    wait_until("create-branch repo actions", || {
        repo.actions() == vec!["create:feature".to_string(), "checkout:feature".to_string()]
    });
}

fn open_create_branch_prompt_for_enter_test(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repo_id: RepoId,
) {
    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

/// Typing an existing branch name into "Create branch from…" with Checkout on
/// used to fail with git's "already exists" error. Instead the prompt should
/// hand over to the BranchExistsPrompt, and "Overwrite & checkout" should
/// dispatch the force create-and-checkout action.
#[gpui::test]
fn create_branch_popover_existing_name_offers_overwrite_and_checkout(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("branch-exists-overwrite");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    wait_until("tracked repo branches to load", || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .is_some_and(|r| matches!(r.branches, Loadable::Ready(_)))
    });
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    open_create_branch_prompt_for_enter_test(cx, &view, repo_id);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                // Deliberately hide `main` from this window's branch snapshot.
                // The backend remains authoritative and reports the collision,
                // covering another process creating the ref after UI preflight.
                let mut stale_state = host.state.as_ref().clone();
                stale_state
                    .repos
                    .iter_mut()
                    .find(|repo| repo.id == repo_id)
                    .expect("active repo in stale UI snapshot")
                    .branches = Loadable::Ready(Arc::new(Vec::new()));
                host.state = Arc::new(stale_state);
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("enter");
    wait_for_branch_exists_prompt(&store, &view, cx);

    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.is_open(),
            "expected the existing-name submit to keep a popover open"
        );
        assert!(
            matches!(host.popover, Some(PopoverKind::BranchExistsPrompt { .. })),
            "expected the BranchExistsPrompt, got {:?}",
            host.popover
        );
    });
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected no git actions before the user chooses"
    );
    assert_eq!(
        repo.create_attempts(),
        vec!["main@HEAD".to_string()],
        "the prompt must come from the repository collision, not a stale UI preflight"
    );

    click_debug_selector(cx, "branch_exists_overwrite");

    wait_until("force create-and-checkout repo action", || {
        repo.actions() == vec!["force-create-and-checkout:main".to_string()]
    });
    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Overwrite to close the popover");
}

/// The other BranchExistsPrompt choice: check out the existing branch as-is
/// rather than moving it.
#[gpui::test]
fn create_branch_popover_existing_name_can_checkout_existing_branch(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("branch-exists-checkout");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    wait_until("tracked repo branches to load", || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .is_some_and(|r| matches!(r.branches, Loadable::Ready(_)))
    });
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    open_create_branch_prompt_for_enter_test(cx, &view, repo_id);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("enter");
    wait_for_branch_exists_prompt(&store, &view, cx);

    click_debug_selector(cx, "branch_exists_checkout_existing");

    wait_until("checkout-existing repo action", || {
        repo.actions() == vec!["checkout:main".to_string()]
    });
    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Checkout existing to close the popover");
}

#[gpui::test]
fn replacing_branch_exists_prompt_cancels_it_and_allows_the_same_collision_to_retry(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("branch-exists-replaced");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    open_create_branch_prompt_for_enter_test(cx, &view, repo_id);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("enter");
    wait_for_branch_exists_prompt(&store, &view, cx);

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.open_repository_switcher_centered(window, cx);
        });
    });
    wait_until("replaced branch collision prompt to be cancelled", || {
        store.snapshot().branch_exists_prompt.is_none()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx)
        });
        assert!(matches!(
            view.read(app).popover_host.read(app).popover,
            Some(PopoverKind::RepoPicker {
                scope: RepoPickerScope::All
            })
        ));
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
        });
    });

    open_create_branch_prompt_for_enter_test(cx, &view, repo_id);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("enter");
    wait_for_branch_exists_prompt(&store, &view, cx);

    assert_eq!(
        repo.create_attempts(),
        vec!["main@HEAD".to_string(), "main@HEAD".to_string()],
        "the same collision should prompt again after the replacement was cancelled"
    );
}

#[gpui::test]
fn branch_exists_prompt_owns_focus_tabs_within_actions_and_escape_cancels(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("branch-exists-keyboard");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    open_create_branch_prompt_for_enter_test(cx, &view, repo_id);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("enter");
    wait_for_branch_exists_prompt(&store, &view, cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert!(matches!(
            host.popover,
            Some(PopoverKind::BranchExistsPrompt { .. })
        ));
        assert_window_focus(
            window,
            app,
            host.tab_scope.container().clone(),
            "expected the confirmation dialog to take focus from the hidden branch input",
        );
    });
    assert!(store.snapshot().branch_exists_prompt.is_some());
    let bounds = cx
        .debug_bounds("app_popover")
        .expect("expected branch-exists dialog bounds");
    assert!(
        bounds.size.width >= gpui::px(540.0),
        "expected rendered three-action dialog to be at least 540px wide, got {:?}",
        bounds.size.width
    );

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let cancel_focus = cx.update(|window, app| window.focused(app).expect("Cancel should focus"));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let checkout_focus =
        cx.update(|window, app| window.focused(app).expect("Checkout existing should focus"));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let overwrite_focus =
        cx.update(|window, app| window.focused(app).expect("Overwrite should focus"));
    assert_ne!(cancel_focus, checkout_focus);
    assert_ne!(checkout_focus, overwrite_focus);
    assert_ne!(cancel_focus, overwrite_focus);

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        assert_eq!(
            window.focused(app),
            Some(cancel_focus),
            "expected Tab to wrap within the three dialog actions"
        );
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert!(!view.read(app).popover_host.read(app).is_open());
    });
    wait_until("branch collision prompt cancellation", || {
        store.snapshot().branch_exists_prompt.is_none()
    });
    assert!(repo.actions().is_empty());
}

#[gpui::test]
fn branch_picker_create_collision_reaches_shared_prompt(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("branch-picker-collision");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                branch_picker::activate(
                    host,
                    repo_id,
                    branch_picker::BranchPickerNavTarget::CreateBranch("main".to_string()),
                    window,
                    cx,
                );
            });
        });
    });
    wait_for_branch_exists_prompt(&store, &view, cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert!(matches!(
            view.read(app).popover_host.read(app).popover,
            Some(PopoverKind::BranchExistsPrompt { .. })
        ));
    });
    assert!(store.snapshot().branch_exists_prompt.is_some());
    assert_eq!(repo.create_attempts().len(), 1);
    assert!(
        repo.actions().is_empty(),
        "branch-picker collisions must wait for confirmation before mutating a ref or checking out"
    );
}

#[gpui::test]
fn create_branch_popover_enter_with_empty_input_does_not_close_or_create(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("create-branch-empty-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    (PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    })
                    .invoked_by("create_branch_btn".into()),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("create_branch_btn"));
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected Enter to respect the disabled Create action when the name is empty"
    );
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("create_branch_btn"));
    });

    std::thread::sleep(Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected empty input to avoid create-branch actions"
    );
}

/// The group menu opens this prompt pre-filled with `feat/`, and git rejects a
/// ref ending in `/`. The Create button is gated on that, so Enter has to be
/// too — otherwise the seeded prompt turns one keystroke into an error toast.
#[gpui::test]
fn create_branch_popover_enter_with_a_bare_group_prefix_does_not_close_or_create(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("create-branch-prefix-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: "feat/".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    // The prompt really did open pre-filled: without this the test would pass
    // on an empty input and prove nothing about the prefix.
    cx.update(|_window, app| {
        let text = view
            .read(app)
            .popover_host
            .read(app)
            .create_branch_input
            .read(app)
            .text();
        assert_eq!(
            text, "feat/",
            "expected the prompt to seed the group prefix"
        );
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected Enter on a bare group prefix to leave the prompt open"
    );

    std::thread::sleep(Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected a bare group prefix to avoid create-branch actions"
    );
}

mod checkout_picker {
    use super::super::super::branch_picker::{self, BranchPickerNavTarget};
    use super::super::super::picker_nav::PickerNavRows as _;
    use super::*;
    use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
    use crate::view::test_support::{push_test_state, redraw};
    use gitcomet_core::domain::{RefMetadata, RemoteBranch};
    use gitcomet_state::model::{RepoId, RepoState};

    fn commit_id(hex: &str) -> CommitId {
        CommitId(Arc::from(hex))
    }

    fn local(name: &str) -> Branch {
        Branch {
            name: name.to_string(),
            target: commit_id("399f41d0000000000000000000000000000000aa"),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }
    }

    fn remote(remote: &str, name: &str) -> RemoteBranch {
        RemoteBranch {
            remote: remote.to_string(),
            name: name.to_string(),
            target: commit_id("a12bc3d0000000000000000000000000000000bb"),
        }
    }

    /// A repo on `main` with two local branches, two remote refs (one of which
    /// is the `origin/HEAD` symref), and loaded ref metadata.
    fn repo_with_branches(repo_id: RepoId) -> RepoState {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/branches/main"));
        repo.head_branch = Loadable::Ready("main".to_string());
        repo.branches = Loadable::Ready(Arc::new(vec![local("main"), local("feat/badges")]));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![
            remote("origin", "main"),
            remote("origin", "HEAD"),
        ]));
        repo.ref_metadata = Loadable::Ready(Arc::new(FxHashMap::from_iter([
            (
                "main".to_string(),
                RefMetadata {
                    author: "Ada Lovelace".to_string(),
                    committed_at: 1_754_870_400,
                    summary: "improve font loading".to_string(),
                },
            ),
            (
                "origin/main".to_string(),
                RefMetadata {
                    author: "Ada Lovelace".to_string(),
                    committed_at: 1_754_870_400,
                    summary: "improve font loading".to_string(),
                },
            ),
        ])));
        repo
    }

    fn open_checkout_picker(
        cx: &mut gpui::TestAppContext,
        repo: RepoState,
        repo_id: RepoId,
    ) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate();
            GitCometView::new(store, events, None, window, cx)
        });

        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            view.update(app, |this, cx| {
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
            let _ = window.draw(app);
        });
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        PopoverKind::BranchPicker {
                            purpose: BranchPickerPurpose::Checkout,
                        },
                        gpui::point(gpui::px(120.0), gpui::px(72.0)),
                        window,
                        cx,
                    );
                });
            });
        });
        redraw(cx);

        (view, cx)
    }

    #[gpui::test]
    fn lists_local_and_remote_branches_and_marks_head(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let (rows, marked_index) = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            let built = branch_picker::cached(host, "");
            (built.payloads.to_vec(), built.marked_index)
        });

        assert_eq!(
            rows,
            vec![
                BranchPickerNavTarget::Ref("main".to_string()),
                BranchPickerNavTarget::Ref("feat/badges".to_string()),
                BranchPickerNavTarget::RemoteBranch {
                    remote: "origin".to_string(),
                    branch: "main".to_string(),
                },
            ],
            "origin/HEAD is a symref and must not be listed as a branch"
        );
        assert_eq!(
            marked_index,
            Some(0),
            "the check belongs on the checked-out branch, indexed before filtering"
        );

        redraw(cx);
        assert!(
            cx.debug_bounds("picker_prompt_item_0").is_some(),
            "expected branch rows to render"
        );
    }

    /// The ref name is the row's title; who last touched it and what they said
    /// belongs on a second, quieter line. Every branch row gets that line — one
    /// saying "No commits found" beats a short row in a list of tall ones — so the
    /// list keeps a single row pitch throughout.
    #[gpui::test]
    fn every_branch_row_carries_a_detail_line_of_the_same_height(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let (with_metadata, without_metadata) = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            let built = branch_picker::cached(host, "");
            (
                built.items[0].debug_secondary_text(),
                built.items[1].debug_secondary_text(),
            )
        });

        assert!(
            with_metadata.contains("Ada Lovelace")
                && with_metadata.contains("improve font loading"),
            "author and summary belong on the detail line, got {with_metadata:?}"
        );
        // The fixture has metadata for `main` but not for `feat/badges`.
        assert_eq!(
            without_metadata, "No commits found",
            "a branch with no metadata still gets a detail line"
        );

        redraw(cx);
        let titled = cx
            .debug_bounds("picker_prompt_item_0")
            .expect("expected the branch row to render")
            .size
            .height;
        let plain = cx
            .debug_bounds("picker_prompt_item_1")
            .expect("expected the metadata-less branch row to render")
            .size
            .height;
        assert_eq!(
            titled, plain,
            "rows must share one height so the list does not look ragged"
        );
    }

    /// A backend that does not implement ref metadata latches an empty map rather
    /// than an error, and the trait's contract is that callers fall back to
    /// name-only rows. "No commits found" on every single row would be a worse
    /// answer than no detail line at all.
    #[gpui::test]
    fn rows_stay_name_only_when_the_backend_has_no_ref_metadata(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_branches(repo_id);
        repo.ref_metadata = Loadable::Ready(Arc::new(FxHashMap::default()));
        let (view, cx) = open_checkout_picker(cx, repo, repo_id);

        let details = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::cached(host, "")
                .items
                .iter()
                .map(|item| item.debug_secondary_text())
                .collect::<Vec<_>>()
        });

        assert!(
            details.iter().all(|detail| detail.is_empty()),
            "an empty metadata map means the backend has none, not that every branch lacks commits: {details:?}"
        );
    }

    /// The checked-out branch is marked by its leading icon becoming a check, so
    /// no second check is drawn at the row's trailing edge.
    #[gpui::test]
    fn the_checked_out_branch_carries_its_check_in_the_icon_slot(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        redraw(cx);

        // `main` is HEAD in this fixture, so row 0 is the marked one.
        assert!(
            cx.debug_bounds("picker_prompt_item_icon_0").is_some(),
            "the marked row must still render an icon slot"
        );
        assert!(
            cx.debug_bounds("picker_prompt_item_trailing_check_0")
                .is_none(),
            "a row that turned its icon into a check must not also draw a trailing one"
        );
        assert!(
            cx.debug_bounds("picker_prompt_item_icon_1").is_some(),
            "unmarked rows keep their own branch icon"
        );
    }

    #[gpui::test]
    fn nav_targets_follow_the_rendered_row_order(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let (targets, rendered) = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            let query = "main";
            let targets = branch_picker::nav_targets(host, query).to_vec();
            let built = branch_picker::cached(host, query);
            // What the panel renders, resolved independently of the cached layout.
            let layout = crate::view::components::picker_prompt_layout(&built.items, query);
            let rendered: Vec<_> = layout
                .item_indices
                .iter()
                .map(|ix| built.payloads[*ix].clone())
                .collect();
            (targets, rendered)
        });

        // Sections and multi-part rows sort differently from a plain name list;
        // if these drift, Enter checks out a branch other than the highlighted one.
        assert_eq!(
            targets, rendered,
            "keyboard order must match the rendered order"
        );
    }

    #[gpui::test]
    fn create_row_appears_for_an_unknown_name_and_survives_filtering(
        cx: &mut gpui::TestAppContext,
    ) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::nav_targets(host, "brand-new").to_vec()
        });

        assert_eq!(
            targets,
            vec![BranchPickerNavTarget::CreateBranch("brand-new".to_string())],
            "create row must stay reachable for a name that matches nothing"
        );
    }

    #[gpui::test]
    fn create_row_is_offered_when_only_a_remote_branch_matches(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_branches(repo_id);
        // Only a remote branch is named "release"; creating a local one is legal.
        repo.remote_branches = Loadable::Ready(Arc::new(vec![remote("origin", "release")]));
        let (view, cx) = open_checkout_picker(cx, repo, repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::nav_targets(host, "release").to_vec()
        });

        assert!(
            targets.contains(&BranchPickerNavTarget::CreateBranch("release".to_string())),
            "a query matching only a remote branch should still offer creation: {targets:?}"
        );
    }

    #[gpui::test]
    fn create_row_is_hidden_when_the_query_names_an_existing_local_branch(
        cx: &mut gpui::TestAppContext,
    ) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::nav_targets(host, "main").to_vec()
        });

        assert!(
            !targets
                .iter()
                .any(|t| matches!(t, BranchPickerNavTarget::CreateBranch(_))),
            "must not offer to create a branch that already exists: {targets:?}"
        );
    }

    #[gpui::test]
    fn remote_row_hands_off_to_the_local_name_prompt(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    branch_picker::activate(
                        host,
                        repo_id,
                        BranchPickerNavTarget::RemoteBranch {
                            remote: "origin".to_string(),
                            branch: "main".to_string(),
                        },
                        window,
                        cx,
                    );
                });
            });
        });
        redraw(cx);

        let kind = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        });
        assert!(
            matches!(
                kind,
                Some(PopoverKind::CheckoutRemoteBranchPrompt { ref remote, ref branch, .. })
                    if remote == "origin" && branch == "main"
            ),
            "expected the remote checkout prompt, got {kind:?}"
        );
    }

    #[gpui::test]
    fn metadata_columns_are_not_searchable(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            // "Lovelace" is the author on every row; filtering is by branch
            // name only, so it must not pull branches in.
            branch_picker::nav_targets(host, "Lovelace").to_vec()
        });

        assert_eq!(
            targets,
            vec![BranchPickerNavTarget::CreateBranch("Lovelace".to_string())],
            "author/date/summary must not participate in filtering: {targets:?}"
        );
    }

    /// A repo with enough branches that the list scrolls several viewports.
    fn repo_with_many_branches(repo_id: RepoId, branches: usize) -> RepoState {
        let mut repo = repo_with_branches(repo_id);
        let mut locals = vec![local("main")];
        locals.extend((0..branches).map(|ix| local(&format!("feat/topic-{ix:04}"))));
        repo.branches = Loadable::Ready(Arc::new(locals));
        repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
        repo
    }

    /// The windowed list stands spacers in for the rows it does not render, sized
    /// from the geometry alone. If that arithmetic drifted from what rows really
    /// paint at, scrolling would drift with it — so this pins one against the
    /// other.
    #[gpui::test]
    fn row_geometry_matches_the_height_rows_actually_paint_at(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);
        redraw(cx);

        let geometry = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            let rows = branch_picker::cached(host, "");
            components::PickerPromptGeometry::new(&rows.items, &rows.layout, 100u32)
        });

        let first = cx
            .debug_bounds("picker_prompt_item_0")
            .expect("expected the first row to render");
        let second = cx
            .debug_bounds("picker_prompt_item_1")
            .expect("expected the second row to render");

        assert_eq!(
            first.size.height,
            geometry.row_height(0),
            "a painted row must be exactly as tall as the geometry says"
        );
        assert_eq!(
            second.origin.y - first.origin.y,
            geometry.row_top(1) - geometry.row_top(0),
            "the stride between rows must match the geometry"
        );
    }

    #[gpui::test]
    fn a_long_branch_list_renders_only_the_rows_in_view(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_many_branches(repo_id, 200), repo_id);
        redraw(cx);

        let matched = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::cached(host, "").layout.item_indices.len()
        });

        assert!(matched > 200, "expected a long list, matched {matched}");
        assert!(
            cx.debug_bounds("picker_prompt_item_0").is_some(),
            "the first row is in view"
        );
        assert!(
            cx.debug_bounds("picker_prompt_item_150").is_none(),
            "a row 150 places down must not be built until it is scrolled to"
        );
    }

    /// Windowing must be invisible until you scroll: the spacer standing in for
    /// the rows above the window covers those rows only, not the list's own
    /// padding. Counting the padding twice would nudge every row down and grow
    /// the scrollable height the moment a list got long enough to be windowed.
    #[gpui::test]
    fn windowing_does_not_move_the_first_row(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = open_checkout_picker(cx, repo_with_many_branches(repo_id, 200), repo_id);
        redraw(cx);
        let windowed = cx
            .debug_bounds("picker_prompt_item_0")
            .expect("expected the first row of the long list to render");

        let (_view, cx) = open_checkout_picker(cx, repo_with_many_branches(repo_id, 2), repo_id);
        redraw(cx);
        let short = cx
            .debug_bounds("picker_prompt_item_0")
            .expect("expected the first row of the short list to render");

        assert_eq!(
            windowed.origin, short.origin,
            "a windowed list must start its rows where an unwindowed one does"
        );
        assert_eq!(windowed.size.height, short.size.height);
    }

    /// In a picker Tab and Shift-Tab walk the results, as the arrows do: the
    /// search field keeps focus and nothing is typed into it. The same field
    /// inside the Create branch prompt is a form field, and Tab leaves it
    /// (`create_branch_from_ref_popover_tabs_to_checkout_and_wraps`).
    #[gpui::test]
    fn tab_walks_the_results_of_a_standalone_picker(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_many_branches(repo_id, 5), repo_id);
        redraw(cx);
        let selected = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, app| {
                let host = view.read(app).popover_host.read(app);
                let input = host
                    .branch_picker_search_input
                    .as_ref()
                    .expect("the picker's search field")
                    .read(app);
                assert!(
                    input.focus_handle().is_focused(window),
                    "the search field keeps focus"
                );
                assert_eq!(input.text(), "", "Tab is not typed into the search field");
                host.branch_picker_selected_index
            })
        };

        simulate_key_press(cx, "down");
        redraw(cx);
        let start = selected(cx).expect("the arrow selects a row");
        simulate_key_press(cx, "tab");
        redraw(cx);
        assert_eq!(selected(cx), Some(start + 1), "Tab selects the next result");
        simulate_key_press(cx, "shift-tab");
        redraw(cx);
        assert_eq!(selected(cx), Some(start), "Shift-Tab selects the previous");

        // The Add worktree prompt shows the same field as one of its own:
        // there Tab leaves it for the prompt's next control.
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        PopoverKind::Repo {
                            repo_id,
                            kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                        },
                        gpui::point(gpui::px(120.0), gpui::px(72.0)),
                        window,
                        cx,
                    );
                });
            });
        });
        redraw(cx);
        let search = cx.update(|window, app| {
            let host = view.read(app).popover_host.read(app);
            let search = host
                .branch_picker_search_input
                .as_ref()
                .expect("the prompt's ref field")
                .read(app)
                .focus_handle();
            window.focus(&search, app);
            search
        });
        redraw(cx);
        simulate_key_press(cx, "tab");
        redraw(cx);
        cx.update(|window, app| {
            let host = view.read(app).popover_host.read(app);
            assert!(
                !search.is_focused(window) && host.tab_scope.contains_focused(window, app),
                "Tab moves on within the prompt"
            );
        });
    }

    /// Arrow-up on a freshly opened picker selects the last row. It is far
    /// outside the window, so it only comes into view if navigation scrolls by
    /// the row geometry rather than by a scroll child that does not exist.
    #[gpui::test]
    fn keyboard_navigation_reaches_a_row_outside_the_window(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_many_branches(repo_id, 200), repo_id);
        redraw(cx);

        simulate_key_press(cx, "up");
        redraw(cx);

        let (selected, row_count, last_item_index) = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            let rows = branch_picker::cached(host, "");
            (
                host.branch_picker_selected_index,
                rows.layout.item_indices.len(),
                rows.layout.item_indices.last().copied().unwrap_or_default(),
            )
        });

        assert_eq!(
            selected,
            Some(row_count - 1),
            "arrow-up from an unopened selection lands on the last row"
        );
        // "main" sorts first on name length, then the 200 topics in order, so the
        // last row is the last item that was built.
        assert_eq!(last_item_index, 200);
        assert!(
            cx.debug_bounds("picker_prompt_item_200").is_some(),
            "the selected last row must be scrolled into view and rendered"
        );
    }

    #[gpui::test]
    fn rows_render_without_metadata_before_it_loads(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_branches(repo_id);
        repo.ref_metadata = Loadable::NotLoaded;
        let (view, cx) = open_checkout_picker(cx, repo, repo_id);

        let rows = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::cached(host, "").payloads.to_vec()
        });

        assert_eq!(rows.len(), 3, "picker must be usable before metadata lands");
        redraw(cx);
        assert!(cx.debug_bounds("picker_prompt_item_0").is_some());
    }

    #[gpui::test]
    fn opening_the_picker_requests_ref_metadata_once(cx: &mut gpui::TestAppContext) {
        // End-to-end: the badge's picker is what triggers the on-demand load,
        // and a backend that cannot supply it must not raise an error banner.
        let (store, events, _repo, _workdir) = create_tracking_store("branch-picker-ref-metadata");
        let repo_id = store.snapshot().active_repo.expect("expected active repo");
        let store_for_view = store.clone();
        let (view, cx) = cx.add_window_view(|window, cx| {
            GitCometView::new(store_for_view, events, None, window, cx)
        });

        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            let _ = window.draw(app);
        });

        let ref_metadata_untouched = |snapshot: &Arc<gitcomet_state::model::AppState>| {
            snapshot
                .repos
                .iter()
                .find(|r| r.id == repo_id)
                .is_some_and(|r| matches!(r.ref_metadata, Loadable::NotLoaded))
        };
        assert!(
            ref_metadata_untouched(&store.snapshot()),
            "metadata should not be fetched until a picker that shows it opens"
        );
        let diagnostics_before = store
            .snapshot()
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .map(|r| r.feedback.diagnostics.len())
            .unwrap_or(0);

        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        PopoverKind::BranchPicker {
                            purpose: BranchPickerPurpose::Checkout,
                        },
                        gpui::point(gpui::px(120.0), gpui::px(72.0)),
                        window,
                        cx,
                    );
                });
            });
        });

        wait_until("ref metadata load to be requested", || {
            !ref_metadata_untouched(&store.snapshot())
        });

        // TrackingRepo inherits the trait default (Unsupported), so this lands
        // on the error path — which must stay silent.
        let after = store.snapshot();
        let repo_state = after
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .expect("repo state");
        assert_eq!(
            repo_state.feedback.diagnostics.len(),
            diagnostics_before,
            "an unsupported metadata backend must not push a diagnostic"
        );
    }

    #[gpui::test]
    fn create_row_is_suppressed_while_the_branch_list_is_still_loading(
        cx: &mut gpui::TestAppContext,
    ) {
        // With an empty local list, "switch to main" would become "create main",
        // which git rejects.
        let repo_id = RepoId(1);
        let mut repo = repo_with_branches(repo_id);
        repo.branches = Loadable::Loading;
        let (view, cx) = open_checkout_picker(cx, repo, repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::nav_targets(host, "main").to_vec()
        });

        assert!(
            !targets
                .iter()
                .any(|t| matches!(t, BranchPickerNavTarget::CreateBranch(_))),
            "must not offer creation before the branch list is known: {targets:?}"
        );
    }

    #[gpui::test]
    fn create_row_is_hidden_for_a_case_variant_of_an_existing_branch(
        cx: &mut gpui::TestAppContext,
    ) {
        // `match_items` filters case-insensitively, so "MAIN" shows the `main`
        // row; offering to create "MAIN" too would collide on case-insensitive
        // filesystems.
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let targets = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::nav_targets(host, "MAIN").to_vec()
        });

        assert!(
            !targets
                .iter()
                .any(|t| matches!(t, BranchPickerNavTarget::CreateBranch(_))),
            "must not offer to create a case-variant duplicate: {targets:?}"
        );
    }

    #[gpui::test]
    fn enter_in_a_filtered_branch_row_menu_never_acts_on_the_picker_under_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);
        cx.simulate_input("badges");
        redraw(cx);
        let host = cx.update(|_, app| view.read(app).popover_host.clone());
        cx.update(|_, app| {
            host.update(app, |host, cx| {
                picker_row_menu::open(
                    host,
                    picker_row_menu::PickerRowMenuTarget::Branch {
                        repo_id,
                        row: BranchPickerNavTarget::Ref("feat/badges".into()),
                    },
                    1,
                    point(px(120.), px(72.)),
                    cx,
                );
            });
        });
        redraw(cx);
        assert!(cx.debug_bounds("picker_row_menu").is_some());
        simulate_key_press(cx, "enter");
        redraw(cx);
        assert!(cx.debug_bounds("picker_row_menu").is_some());
        assert!(cx.update(|_, app| host.read(app).branch_picker_selected_index.is_none()));
    }

    #[gpui::test]
    fn enter_reaches_the_create_row_without_arrowing(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        cx.simulate_input("brand-new");
        simulate_key_press(cx, "enter");
        cx.run_until_parked();

        // Creating closes the picker; nothing else in this picker does that for
        // a query matching no existing branch.
        let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
        assert!(
            !is_open,
            "Enter after typing an unknown name should create and dismiss"
        );
    }

    #[gpui::test]
    fn refresh_cannot_redirect_a_keyboard_branch_deletion(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_branches(repo_id);
        let (view, cx) = open_checkout_picker(cx, repo.clone(), repo_id);
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.open_popover_centered(
                    PopoverKind::BranchPicker {
                        purpose: BranchPickerPurpose::Delete,
                    },
                    window,
                    cx,
                );
            });
        });
        redraw(cx);
        simulate_key_press(cx, "down");
        redraw(cx);
        let selected = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                let host = view.read(app).popover_host.read(app);
                let rows = branch_picker::ref_rows_cached(
                    host,
                    branch_picker::RefRowsSpec::branches(true),
                    "",
                );
                if !host.is_open() {
                    return None;
                }
                host.branch_picker_selected_index
                    .and_then(|index| rows.filtered_payload(index).cloned())
            })
        };
        assert_eq!(selected(cx).as_deref(), Some("feat/badges"));
        let refresh = |cx: &mut gpui::VisualTestContext, repo| {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    push_test_state(view, app_state_with_repo(repo, repo_id), cx);
                });
            });
            redraw(cx);
        };
        repo.branches = Loadable::Ready(Arc::new(vec![
            local("a"),
            local("feat/badges"),
            local("main"),
        ]));
        repo.branches_rev += 1;
        refresh(cx, repo.clone());
        assert_eq!(
            selected(cx).as_deref(),
            Some("feat/badges"),
            "Enter must still address the chosen branch"
        );
        repo.branches = Loadable::Ready(Arc::new(vec![local("a"), local("main")]));
        repo.branches_rev += 1;
        refresh(cx, repo);
        assert!(selected(cx).is_none());
    }

    #[gpui::test]
    fn enter_runs_the_branch_picker_action_on_the_selected_upstream(cx: &mut gpui::TestAppContext) {
        use gitcomet_core::domain::{Remote, Upstream};
        let repo_id = RepoId(1);
        for (purpose, expected) in [
            (
                BranchPickerPurpose::FastForward,
                "fast-forward:feat/badges:origin/review:fetch=true",
            ),
            (
                BranchPickerPurpose::Push,
                "push:feat/badges:origin/review:399f41d0000000000000000000000000000000aa:check-default=true",
            ),
        ] {
            let mut repo = repo_with_branches(repo_id);
            repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
                name: "origin".into(),
                url: None,
                default_branch: None,
            }]));
            let mut topic = local("feat/badges");
            topic.upstream = Some(Upstream {
                remote: "origin".into(),
                branch: "review".into(),
            });
            repo.branches = Loadable::Ready(Arc::new(vec![local("main"), topic]));
            repo.remote_branches = Loadable::Ready(Arc::new(vec![remote("origin", "review")]));
            let tracking = Arc::new(TrackingRepo::new(repo.spec.workdir.clone()));
            let state = app_state_with_repo(repo.clone(), repo_id);
            let (view, cx) = open_checkout_picker(cx, repo, repo_id);
            cx.update(|window, app| {
                view.update(app, |view, cx| {
                    view.store.replace_snapshot_for_test(state);
                    view.store.insert_repo_for_test(repo_id, tracking.clone());
                    view.open_popover_centered(PopoverKind::BranchPicker { purpose }, window, cx);
                });
            });
            redraw(cx);
            simulate_key_press(cx, "down");
            simulate_key_press(cx, "enter");
            wait_until("the selected branch operation", || {
                !tracking.actions().is_empty()
            });
            assert_eq!(tracking.actions(), [expected]);
        }
    }

    #[gpui::test]
    fn branch_operations_render_the_same_targets_enter_can_select(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        for bare in [false, true] {
            let mut repo = repo_with_branches(repo_id);
            if bare {
                repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
            }
            repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
                path: "/tmp/branches/linked".into(),
                branch: Some("feat/badges".into()),
                bare: false,
                head: None,
                detached: false,
                last_activity: None,
                missing: false,
            }]));
            let (view, cx) = open_checkout_picker(cx, repo, repo_id);
            for purpose in [BranchPickerPurpose::FastForward, BranchPickerPurpose::Push] {
                cx.update(|window, app| {
                    view.update(app, |view, cx| {
                        view.open_popover_centered(
                            PopoverKind::BranchPicker { purpose },
                            window,
                            cx,
                        );
                    });
                });
                redraw(cx);
                let count = cx.update(|_, app| {
                    view.read(app)
                        .popover_host
                        .read(app)
                        .branch_ref_rows_cache
                        .filtered_len_for_query("")
                });
                assert_eq!(count, Some(if bare { 2 } else { 1 }));
                simulate_key_press(cx, "down");
                redraw(cx);
                let selected = cx.update(|_, app| {
                    let host = view.read(app).popover_host.read(app);
                    let rows = branch_picker::ref_rows_cached(
                        host,
                        super::super::super::search_inputs::ref_rows_spec(host),
                        "",
                    );
                    let linked = rows
                        .payloads
                        .iter()
                        .position(|name| name == "feat/badges")
                        .unwrap();
                    let label = rows.items[linked].debug_display_text();
                    if purpose == BranchPickerPurpose::FastForward {
                        assert!(label.contains("Updates /tmp/branches/linked"), "{label}");
                    } else {
                        assert_eq!(label, "feat/badges");
                    }
                    rows.filtered_payload(host.branch_picker_selected_index.unwrap())
                        .cloned()
                });
                assert_eq!(
                    selected.as_deref(),
                    Some(if bare { "main" } else { "feat/badges" })
                );
            }
        }
    }

    #[gpui::test]
    fn delete_picker_keeps_the_plain_list(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        PopoverKind::BranchPicker {
                            purpose: BranchPickerPurpose::Delete,
                        },
                        gpui::point(gpui::px(120.0), gpui::px(72.0)),
                        window,
                        cx,
                    );
                });
            });
        });
        redraw(cx);

        // The delete picker must not gain remote branches or a create row.
        let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
        assert!(is_open, "expected the delete picker to open");
        assert!(
            cx.debug_bounds("picker_prompt_item_0").is_some(),
            "expected the plain delete list to render"
        );
    }

    #[gpui::test]
    fn filtered_branch_menu_enter_requires_a_highlighted_action(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);
        super::super::check_filtered_row_menu_enter("picker_prompt_item_1", &view, cx);
    }

    /// Right-clicking a branch row floats the very menu that branch's sidebar row
    /// opens — asserted against that model rather than a copied list, so the two
    /// cannot drift apart.
    #[gpui::test]
    fn right_clicking_a_branch_row_offers_the_sidebar_branch_menu(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let row = cx
            .debug_bounds("picker_prompt_item_1")
            .expect("expected a branch row");
        let at = row.center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
        cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::default(),
            button: MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
        let moved = at + gpui::point(gpui::px(1.0), gpui::px(1.0));
        cx.simulate_mouse_move(
            moved,
            Some(gpui::MouseButton::Right),
            gpui::Modifiers::default(),
        );
        redraw(cx);
        assert!(cx.debug_bounds("picker_row_menu").is_none());
        cx.simulate_mouse_up(moved, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        redraw(cx);

        assert!(
            cx.debug_bounds("picker_row_menu").is_some(),
            "right-clicking a branch row should open its menu"
        );
        assert!(
            cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
            "the picker stays open underneath its row menu"
        );

        let host = cx.update(|_window, app| view.read(app).popover_host.clone());
        let (menu_labels, sidebar_labels) = cx.update(|_window, app| {
            host.update(app, |host, cx| {
                let entries = |model: ContextMenuModel| {
                    model
                        .entry_labels()
                        .into_iter()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                };
                let menu = host
                    .picker_row_menu
                    .as_ref()
                    .expect("a menu should be open")
                    .clone();
                (
                    entries(menu.model_for_test(host, cx)),
                    entries(
                        host.context_menu_model(
                            &PopoverKind::BranchMenu {
                                repo_id,
                                target: BranchMenuTarget::local("feat/badges"),
                            },
                            cx,
                        )
                        .expect("the sidebar's branch menu"),
                    ),
                )
            })
        });
        assert_eq!(
            menu_labels, sidebar_labels,
            "the row menu must offer exactly what the branch's sidebar row offers"
        );

        let compare = cx.debug_bounds("context_menu_entry_label_Compare").unwrap();
        cx.simulate_mouse_move(compare.center(), None, gpui::Modifiers::default());
        redraw(cx);
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(350));
        redraw(cx);
        assert!(cx.debug_bounds("context_submenu_1").is_none());

        cx.simulate_keystrokes("up right");
        redraw(cx);
        assert!(
            cx.debug_bounds("context_menu_compare_with_working_tree")
                .is_some()
        );
        cx.simulate_keystrokes("pagedown");
        redraw(cx);
        cx.update(|_, app| {
            let host = host.read(app);
            let root = host.submenus.root.as_ref().unwrap();
            let compare = root.submenu("Compare");
            assert_eq!(host.menu_selection(1, compare), compare.last_selectable());
        });
        cx.simulate_keystrokes("escape");
        redraw(cx);
        assert!(cx.debug_bounds("context_submenu_1").is_none());
        assert!(cx.debug_bounds("picker_row_menu").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        redraw(cx);
        assert!(cx.debug_bounds("picker_row_menu").is_none());
        assert!(
            cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
            "the first Escape closes the menu, not the picker"
        );
    }

    /// The create row names a branch that does not exist yet, so it has nothing
    /// to offer and a right-click leaves it alone.
    #[gpui::test]
    fn right_clicking_the_create_row_opens_nothing(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_checkout_picker(cx, repo_with_branches(repo_id), repo_id);

        let create_row = cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            branch_picker::cached(host, "")
                .payloads
                .iter()
                .position(|row| matches!(row, BranchPickerNavTarget::CreateBranch(_)))
        });
        let Some(create_row) = create_row else {
            return;
        };

        cx.update(|_window, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                let target = picker_row_menu::PickerRowMenuTarget::Branch {
                    repo_id,
                    row: BranchPickerNavTarget::CreateBranch("new".to_string()),
                };
                assert!(!target.has_menu(host), "the create row has no menu to open");
                let _ = (create_row, cx);
            });
        });
    }
}

fn branch_group_entry_labels(model: &ContextMenuModel) -> Vec<String> {
    model
        .entry_labels()
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn branch_group_entry(model: &ContextMenuModel, starts_with: &str) -> (String, bool) {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } if label.starts_with(starts_with) => {
                Some((label.to_string(), disabled_reason.is_some()))
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "expected an entry starting with `{starts_with}`, got {:?}",
                branch_group_entry_labels(model)
            )
        })
}

/// The action an entry actually carries, so a test can assert that activating
/// the label the user clicked does what the label says.
fn branch_group_entry_action(model: &ContextMenuModel, starts_with: &str) -> ContextMenuAction {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.starts_with(starts_with) => {
                Some(action.as_ref().clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "expected an entry starting with `{starts_with}`, got {:?}",
                branch_group_entry_labels(model)
            )
        })
}

#[gpui::test]
fn review_ancestor_collapse_during_search_preserves_saved_collapse(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(529);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/ancestor-collapse"),
        },
    );
    repo.head_branch = Loadable::Ready("feat/a".into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feat/a".into(),
        target: CommitId("a".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let state = Arc::new(AppState {
        active_repo: Some(repo_id),
        repos: vec![repo],
        ..AppState::test_default()
    });
    let (pane, host) = cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            crate::view::test_support::push_test_state(view, state, cx);
            (view.sidebar_pane.clone(), view.popover_host.clone())
        })
    });
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.set_collapsed_keys_for_test(&["group:local:feat"]);
            pane.set_branch_filter_query_for_test("feat");
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            assert!(
                presentation.rows.iter().any(|row| matches!(
                    row,
                    BranchSidebarRow::GroupHeader { path, collapsed: false, .. } if path == "feat"
                )),
                "search must reveal the saved collapsed group"
            );
        })
    });
    // Activate the action taken from the real menu model. A synthetic pointer
    // click can dismiss a popover without ever invoking its entry.
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            let model = host
                .context_menu_model(
                    &PopoverKind::SidebarAncestorMenu {
                        repo_id,
                        section: BranchSection::Local,
                    },
                    cx,
                )
                .unwrap();
            let action = branch_group_entry_action(&model, "Collapse feat/");
            host.context_menu_activate_action(action, window, cx);
        })
    });
    cx.update(|_, app| {
        assert!(
            pane.read(app)
                .collapsed_items_for_test()
                .contains("group:local:feat"),
            "Collapse must leave the saved group collapsed even while search reveals it"
        )
    });
}

/// Builds a repo whose branch list is `main`, `feat/a`, `feat/b/c` and
/// `features/x`, plus `origin/feat/a`, then returns the group menu's model.
pub(super) fn branch_group_menu_model(
    cx: &mut gpui::TestAppContext,
    section: BranchSection,
    remote: Option<&str>,
    path: &str,
    configure: impl FnOnce(&mut RepoState),
) -> ContextMenuModel {
    branch_group_menu_model_filtered(cx, section, remote, path, "", configure)
}

fn branch_group_menu_model_filtered(
    cx: &mut gpui::TestAppContext,
    section: BranchSection,
    remote: Option<&str>,
    path: &str,
    filter: &str,
    configure: impl FnOnce(&mut RepoState),
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(81);
    let branch = |name: &str| Branch {
        name: name.to_string(),
        target: CommitId("aaaaaaaaaaaa".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let remote_branch = |remote: &str, name: &str| gitcomet_core::domain::RemoteBranch {
        remote: remote.to_string(),
        name: name.to_string(),
        target: CommitId("aaaaaaaaaaaa".into()),
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                RepoSpec {
                    workdir: std::env::temp_dir().join(format!(
                        "gitcomet_ui_test_{}_branch_group_menu",
                        std::process::id()
                    )),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![
                branch("main"),
                branch("feat/a"),
                branch("feat/b/c"),
                branch("features/x"),
            ]));
            repo.remote_branches = Loadable::Ready(Arc::new(vec![
                remote_branch("origin", "feat/a"),
                remote_branch("origin", "features/x"),
                remote_branch("upstream", "feat/z"),
            ]));
            configure(&mut repo);

            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            this.popover_host.update(cx, |host, cx| {
                host.set_branch_filter_query(filter.to_string(), cx);
            });
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(
                    &PopoverKind::BranchGroupMenu {
                        collapsed: false,
                        repo_id,
                        section,
                        remote: remote.map(ToOwned::to_owned),
                        path: path.to_string(),
                    },
                    cx,
                )
            })
        })
        .expect("expected a branch group context menu model")
    })
}

/// Activates the group menu's delete entry and returns the member list the
/// confirmation was opened with.
///
/// Goes through the executor rather than reading the entry's payload: the names
/// are resolved when the entry fires, so the payload no longer carries them.
fn branch_group_delete_confirm_names(
    cx: &mut gpui::TestAppContext,
    section: BranchSection,
    remote: Option<&str>,
    path: &str,
    filter: &str,
) -> Vec<String> {
    branch_group_delete_confirm_names_with_head(cx, section, remote, path, filter, "main", |_| {})
}

fn branch_group_delete_confirm_names_with_head(
    cx: &mut gpui::TestAppContext,
    section: BranchSection,
    remote: Option<&str>,
    path: &str,
    filter: &str,
    head: &str,
    configure: impl FnOnce(&mut RepoState),
) -> Vec<String> {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(85);
    let branch = |name: &str| Branch {
        name: name.to_string(),
        target: CommitId("aaaaaaaaaaaa".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                RepoSpec {
                    workdir: std::env::temp_dir().join(format!(
                        "gitcomet_ui_test_{}_group_delete_confirm",
                        std::process::id()
                    )),
                },
            );
            repo.head_branch = Loadable::Ready(head.to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![
                branch("main"),
                branch("feat/a"),
                branch("feat/b/c"),
                branch("features/x"),
            ]));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "feat/a".to_string(),
                    target: CommitId("aaaaaaaaaaaa".into()),
                }]));
            configure(&mut repo);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            this.popover_host.update(cx, |host, cx| {
                host.set_branch_filter_query(filter.to_string(), cx);
            });
            cx.notify();
        });
    });

    let host = cx.update(|_window, app| view.read(app).popover_host.clone());
    let action = cx.update(|_window, app| {
        host.update(app, |host, cx| {
            let model = host
                .context_menu_model(
                    &PopoverKind::BranchGroupMenu {
                        collapsed: false,
                        repo_id,
                        section,
                        remote: remote.map(ToOwned::to_owned),
                        path: path.to_string(),
                    },
                    cx,
                )
                .expect("expected a branch group context menu model");
            model
                .items
                .iter()
                .find_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. } if label.starts_with("Delete") => {
                        Some((**action).clone())
                    }
                    _ => None,
                })
                .expect("expected a delete entry")
        })
    });

    cx.update(|window, app| {
        host.update(app, |host, cx| {
            host.context_menu_activate_action(action.clone(), window, cx);
        });
    });
    cx.run_until_parked();

    cx.update(
        |_window, app| match host.read(app).popover_kind_for_tests() {
            Some(PopoverKind::DeleteBranchesConfirm { names, .. }) => names,
            other => panic!("expected a delete confirmation, got {other:?}"),
        },
    )
}

#[gpui::test]
fn branch_group_menu_offers_tree_create_and_delete(cx: &mut gpui::TestAppContext) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", |_repo| {});
    let labels = branch_group_entry_labels(&model);

    // Expanded by default, so the toggle offers to close it.
    assert!(labels.iter().any(|label| label == "Collapse"));
    assert!(labels.iter().any(|label| label == "Expand all under here"));
    assert!(
        labels
            .iter()
            .any(|label| label == "Collapse all under here")
    );
    assert_eq!(
        branch_group_entry(&model, "Create branch").0,
        "Create branch in feat/"
    );
    // `features/x` shares a name prefix but is a different folder, so the group
    // holds exactly `feat/a` and `feat/b/c`.
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 2 branches in feat/"
    );
}

/// `feat` must not swallow `features`: membership is tested against `feat/`,
/// not the bare prefix.
#[gpui::test]
fn branch_group_menu_does_not_count_a_sibling_with_the_same_name_prefix(
    cx: &mut gpui::TestAppContext,
) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "features", |_repo| {});
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 1 branch in features/"
    );
}

/// The checked-out branch cannot be deleted, so counting it would promise
/// something the delete cannot do.
#[gpui::test]
fn branch_group_menu_excludes_the_current_branch_from_the_delete_count(
    cx: &mut gpui::TestAppContext,
) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", |repo| {
        repo.head_branch = Loadable::Ready("feat/a".to_string());
    });
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 1 branch in feat/"
    );
}

#[gpui::test]
fn branch_group_menu_disables_delete_when_nothing_is_deletable(cx: &mut gpui::TestAppContext) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", |repo| {
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: "feat/only".to_string(),
            target: CommitId("aaaaaaaaaaaa".into()),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.head_branch = Loadable::Ready("feat/only".to_string());
    });
    assert!(branch_group_entry(&model, "Delete").1);
}

/// A remote group holds remote-tracking refs, which cannot be created locally,
/// and its delete has to say it acts on the remote.
#[gpui::test]
fn branch_group_menu_for_a_remote_drops_create_and_targets_the_remote(
    cx: &mut gpui::TestAppContext,
) {
    let model = branch_group_menu_model(cx, BranchSection::Remote, Some("origin"), "feat", |_r| {});
    let labels = branch_group_entry_labels(&model);

    assert!(
        !labels
            .iter()
            .any(|label| label.starts_with("Create branch"))
    );
    // `upstream/feat/z` lives under a different remote and must not be counted,
    // and the label names the group so it cannot read as remote-wide.
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 1 branch in origin/feat/"
    );
}

#[gpui::test]
fn branch_group_menu_delete_opens_a_confirm_carrying_the_members(cx: &mut gpui::TestAppContext) {
    let names = branch_group_delete_confirm_names(cx, BranchSection::Local, None, "feat", "");
    assert_eq!(names, vec!["feat/a".to_string(), "feat/b/c".to_string()]);
}

/// With both `feat` and `feat/a` present the tree renders the `feat/` group and
/// then `feat` itself as a row inside it, so a prefix-only member test would put
/// "Delete 2 branches" above three rows and leave `feat` behind.
#[gpui::test]
fn branch_group_menu_counts_a_branch_named_exactly_the_group(cx: &mut gpui::TestAppContext) {
    let add_bare = |repo: &mut RepoState| {
        let Loadable::Ready(branches) = &repo.branches else {
            panic!("expected a ready branch list");
        };
        let mut branches = branches.as_ref().clone();
        branches.push(Branch {
            name: "feat".to_string(),
            target: CommitId("aaaaaaaaaaaa".into()),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        });
        repo.branches = Loadable::Ready(Arc::new(branches));
    };

    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", add_bare);
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 3 branches in feat/"
    );

    let names = branch_group_delete_confirm_names_with_head(
        cx,
        BranchSection::Local,
        None,
        "feat",
        "",
        "main",
        add_bare,
    );
    assert_eq!(
        names,
        vec![
            "feat/a".to_string(),
            "feat/b/c".to_string(),
            "feat".to_string()
        ],
        "the branch the group draws as its own child has to reach the confirm"
    );
}

/// The bare-name member must not drag in a sibling that merely shares the
/// prefix: `features` is its own group, not a row inside `feat/`.
#[gpui::test]
fn branch_group_menu_still_excludes_prefix_siblings(cx: &mut gpui::TestAppContext) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", |_repo| {});
    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 2 branches in feat/",
        "`features/x` is a sibling group, not a member"
    );
}

#[gpui::test]
fn branch_group_menu_create_entry_seeds_the_group_prefix(cx: &mut gpui::TestAppContext) {
    let model = branch_group_menu_model(cx, BranchSection::Local, None, "feat", |_repo| {});

    let action = model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.starts_with("Create branch") => {
                Some((**action).clone())
            }
            _ => None,
        })
        .expect("expected a create entry");

    match action {
        ContextMenuAction::OpenPopover {
            kind:
                PopoverKind::CreateBranchFromRefPrompt {
                    name_prefix,
                    target,
                    ..
                },
        } => {
            assert_eq!(name_prefix, "feat/");
            assert_eq!(
                target, "main",
                "a new branch forks from the checked-out one"
            );
        }
        _ => panic!("expected the create entry to open the create-branch prompt"),
    }
}

/// Builds the branch section menu with `pins` already pinned.
fn branch_section_menu_model(
    cx: &mut gpui::TestAppContext,
    section: BranchSection,
    pins: &[(BranchSection, &str)],
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(82);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_pinned_section_menu",
        std::process::id()
    ));
    let pinned_keys: std::collections::BTreeSet<String> = pins
        .iter()
        .map(|(section, name)| crate::view::branch_sidebar::branch_pin_storage_key(*section, name))
        .collect();

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            // The count mirrors the rendered rows, and the row builder drops a
            // pin whose branch is gone — so the pinned branches have to exist.
            repo.branches = Loadable::Ready(Arc::new(
                ["feat/a", "feat/b"]
                    .into_iter()
                    .map(|name| Branch {
                        name: name.to_string(),
                        target: CommitId("aaaaaaaaaaaa".into()),
                        upstream: None,
                        divergence: None,
                        publication: Default::default(),
                        committed_at: None,
                    })
                    .collect(),
            ));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "feat/c".to_string(),
                    target: CommitId("aaaaaaaaaaaa".into()),
                }]));
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            this.popover_host.update(cx, |host, cx| {
                host.set_pinned_branches(
                    [(workdir.clone(), pinned_keys.clone())]
                        .into_iter()
                        .collect(),
                    cx,
                );
            });
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(&PopoverKind::BranchSectionMenu { repo_id, section }, cx)
            })
        })
        .expect("expected a branch section context menu model")
    })
}

#[gpui::test]
fn remote_section_menu_omits_the_actions_of_one_remote(cx: &mut gpui::TestAppContext) {
    let model = branch_section_menu_model(cx, BranchSection::Remote, &[]);
    let labels = branch_group_entry_labels(&model);
    for label in [
        "Edit fetch URL",
        "Edit push URL",
        "Remove remote",
        "Delete remote branch",
        "Add branch",
    ] {
        assert!(!labels.iter().any(|have| have == label), "{label}");
    }
}

#[gpui::test]
fn branch_section_menu_counts_only_its_own_section(cx: &mut gpui::TestAppContext) {
    let model = branch_section_menu_model(
        cx,
        BranchSection::Local,
        &[
            (BranchSection::Local, "feat/a"),
            (BranchSection::Local, "feat/b"),
            // A remote pin must not inflate the local section's count.
            (BranchSection::Remote, "origin/feat/c"),
        ],
    );

    assert_eq!(
        branch_group_entry(&model, "Unpin all").0,
        "Unpin all local (2)"
    );
    assert!(!branch_group_entry(&model, "Unpin all").1);
}

#[gpui::test]
fn branch_section_menu_disables_unpin_all_when_nothing_is_pinned(cx: &mut gpui::TestAppContext) {
    let model = branch_section_menu_model(cx, BranchSection::Local, &[]);

    assert_eq!(
        branch_group_entry(&model, "Unpin all").0,
        "Unpin all local (0)"
    );
    assert!(branch_group_entry(&model, "Unpin all").1);
}

/// Drives a context-menu action through the real host → sidebar-pane path and
/// hands back the sidebar's collapse and pin sets afterwards.
fn activate_sidebar_action(
    cx: &mut gpui::TestAppContext,
    pins: &[(BranchSection, &str)],
    action: ContextMenuAction,
) -> (BTreeSet<String>, BTreeSet<String>) {
    activate_sidebar_action_filtered(cx, pins, "", action)
}

/// [`activate_sidebar_action`] with a live branch filter, mirrored into both the
/// pane (which the action reads) and the host (which labels the menu).
fn activate_sidebar_action_filtered(
    cx: &mut gpui::TestAppContext,
    pins: &[(BranchSection, &str)],
    filter: &str,
    action: ContextMenuAction,
) -> (BTreeSet<String>, BTreeSet<String>) {
    activate_sidebar_action_with(cx, pins, filter, &[], |_host, _cx| action)
}

/// [`activate_sidebar_action`] with the collapse set seeded, and the action
/// chosen from the live host rather than passed in — so a test can activate the
/// action a menu entry actually carries instead of restating it.
fn activate_sidebar_action_with(
    cx: &mut gpui::TestAppContext,
    pins: &[(BranchSection, &str)],
    filter: &str,
    collapsed_keys: &[&str],
    pick: impl FnOnce(&mut PopoverHost, &mut gpui::Context<PopoverHost>) -> ContextMenuAction,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(83);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_sidebar_action",
        std::process::id()
    ));
    let branch = |name: &str| Branch {
        name: name.to_string(),
        target: CommitId("aaaaaaaaaaaa".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![
                branch("main"),
                branch("feat/a"),
                branch("feat/b/c"),
                branch("features/x"),
            ]));
            repo.remote_branches = Loadable::Ready(Arc::new(
                ["origin", "upstream", "team/origin"]
                    .into_iter()
                    .flat_map(|remote| {
                        ["feat/a", "feat/b/c", "features/x", "main"]
                            .into_iter()
                            .map(move |name| gitcomet_core::domain::RemoteBranch {
                                remote: remote.into(),
                                name: name.into(),
                                target: CommitId("aaaaaaaaaaaa".into()),
                            })
                    })
                    .collect(),
            ));
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    // Both the pin toggle and the menu action reach back into the root view to
    // schedule a settings persist, so they must not run nested inside a
    // `view.update` — that is the root→pane→root re-entrancy panic, and it is a
    // property of this test harness, not of the click path in the app.
    let (host, pane) = cx.update(|_window, app| {
        let this = view.read(app);
        (this.popover_host.clone(), this.sidebar_pane.clone())
    });
    cx.update(|_window, app| {
        pane.update(app, |pane, cx| {
            for (section, name) in pins {
                let key = crate::view::branch_sidebar::branch_pin_storage_key(*section, name);
                pane.toggle_sidebar_pin(repo_id, key, cx);
            }
            pane.set_branch_filter_query_for_test(filter);
            if !collapsed_keys.is_empty() {
                pane.set_collapsed_keys_for_test(collapsed_keys);
            }
        });
        host.update(app, |host, cx| {
            host.set_branch_filter_query(filter.to_string(), cx);
        });
    });
    cx.run_until_parked();

    cx.update(|window, app| {
        host.update(app, |host, cx| {
            let action = pick(host, cx);
            host.context_menu_activate_action(action, window, cx);
        });
    });
    cx.run_until_parked();

    cx.update(|_window, app| {
        let pane = view.read(app).sidebar_pane.read(app);
        (
            pane.collapsed_items_for_test(),
            pane.pinned_branches_for_test(),
        )
    })
}

/// Collapsing recursively has to reach the nested `feat/b` group and stop at the
/// `features/` sibling, through the real action path rather than the helper.
#[gpui::test]
fn recursive_collapse_action_reaches_nested_groups_only(cx: &mut gpui::TestAppContext) {
    let (collapsed, _pins) = activate_sidebar_action(
        cx,
        &[],
        ContextMenuAction::SetBranchGroupCollapsedRecursive {
            section: BranchSection::Local,
            remote: None,
            path: "feat".to_string(),
            collapsed: true,
        },
    );

    assert!(collapsed.contains("group:local:feat"));
    assert!(collapsed.contains("group:local:feat/b"));
    assert!(
        !collapsed.contains("group:local:features"),
        "a sibling sharing a name prefix must be left alone, got {collapsed:?}"
    );
}

#[gpui::test]
fn recursive_expand_action_clears_the_same_keys(cx: &mut gpui::TestAppContext) {
    let (collapsed, _pins) = activate_sidebar_action(
        cx,
        &[],
        ContextMenuAction::SetBranchGroupCollapsedRecursive {
            section: BranchSection::Local,
            remote: None,
            path: "feat".to_string(),
            collapsed: false,
        },
    );

    // Expanding from the default (expanded) state is a no-op, so nothing may be
    // written — a stray key here would persist junk into the session file.
    assert!(!collapsed.contains("group:local:feat"), "got {collapsed:?}");
}

#[gpui::test]
fn unpin_all_action_clears_only_its_own_section(cx: &mut gpui::TestAppContext) {
    let (_collapsed, pins) = activate_sidebar_action(
        cx,
        &[
            (BranchSection::Local, "feat/a"),
            (BranchSection::Local, "feat/b/c"),
            (BranchSection::Remote, "origin/feat/a"),
        ],
        ContextMenuAction::UnpinAllBranches {
            repo_id: RepoId(83),
            section: BranchSection::Local,
        },
    );

    assert_eq!(
        pins,
        ["remote:origin/feat/a".to_string()]
            .into_iter()
            .collect::<BTreeSet<_>>(),
        "the remote section's pins must survive"
    );
}

/// "Unpin all (N)" counts the rows the filter leaves on screen, so the action
/// has to remove exactly those. Retaining by section alone would delete pins the
/// count never mentioned.
#[gpui::test]
fn unpin_all_action_clears_only_the_pins_the_filter_shows(cx: &mut gpui::TestAppContext) {
    let (_collapsed, pins) = activate_sidebar_action_filtered(
        cx,
        &[
            (BranchSection::Local, "feat/a"),
            (BranchSection::Local, "feat/b/c"),
        ],
        "b/c",
        ContextMenuAction::UnpinAllBranches {
            repo_id: RepoId(83),
            section: BranchSection::Local,
        },
    );

    assert_eq!(
        pins,
        ["local:feat/a".to_string()]
            .into_iter()
            .collect::<BTreeSet<_>>(),
        "a pin the filter hides is not one of the rows the menu offered to clear"
    );
}

/// A pin whose branch is gone renders no row and is not in the menu's count, so
/// clearing the section must leave it alone rather than quietly tidying it up.
#[gpui::test]
fn unpin_all_action_leaves_pins_for_branches_that_no_longer_exist(cx: &mut gpui::TestAppContext) {
    let (_collapsed, pins) = activate_sidebar_action(
        cx,
        &[
            (BranchSection::Local, "feat/a"),
            (BranchSection::Local, "feat/deleted"),
        ],
        ContextMenuAction::UnpinAllBranches {
            repo_id: RepoId(83),
            section: BranchSection::Local,
        },
    );

    assert_eq!(
        pins,
        ["local:feat/deleted".to_string()]
            .into_iter()
            .collect::<BTreeSet<_>>(),
        "only the rendered pin was counted, so only it may be removed"
    );
}

/// The tree filters branch names before building the group tree, so a filtered
/// `feat/` row lists only its matches. A menu counting the whole group would
/// offer to delete branches that are not on screen.
#[gpui::test]
fn branch_group_menu_scopes_to_the_branch_filter(cx: &mut gpui::TestAppContext) {
    let model =
        branch_group_menu_model_filtered(cx, BranchSection::Local, None, "feat", "b/c", |_r| {});

    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 1 branch matching in feat/",
        "the label has to say the set is narrowed, not imply the whole group"
    );

    let names = branch_group_delete_confirm_names(cx, BranchSection::Local, None, "feat", "b/c");
    assert_eq!(
        names,
        vec!["feat/b/c".to_string()],
        "the confirm must carry only what the filtered row shows"
    );
}

/// A blank query is not a filter — `matches_branch_filter` treats it as
/// matching everything, so the menu must not narrow to nothing.
#[gpui::test]
fn branch_group_menu_treats_a_blank_filter_as_no_filter(cx: &mut gpui::TestAppContext) {
    let model =
        branch_group_menu_model_filtered(cx, BranchSection::Local, None, "feat", "   ", |_r| {});

    assert_eq!(
        branch_group_entry(&model, "Delete").0,
        "Delete 2 branches in feat/"
    );
}

/// The row builder drops a pin whose branch is gone, so counting raw keys would
/// put "Unpin all (3)" above a single row.
#[gpui::test]
fn branch_section_menu_ignores_pins_for_branches_that_no_longer_exist(
    cx: &mut gpui::TestAppContext,
) {
    let model = branch_section_menu_model(
        cx,
        BranchSection::Local,
        &[
            (BranchSection::Local, "feat/a"),
            // Pinned once, then deleted — the repo's branch list has no such
            // branch, so no row renders for it.
            (BranchSection::Local, "feat/deleted"),
        ],
    );

    assert_eq!(
        branch_group_entry(&model, "Unpin all").0,
        "Unpin all local (1)"
    );
}

/// The create prompt can open pre-filled with a group prefix, and git rejects a
/// ref ending in `/`. Guarding only on "non-empty" would light the Create button
/// the instant that prompt opens and turn Enter into an error toast.
#[test]
fn a_bare_group_prefix_is_not_a_submittable_branch_name() {
    use crate::view::panels::popover::is_submittable_branch_name;

    assert!(!is_submittable_branch_name(""));
    assert!(!is_submittable_branch_name("   "));
    assert!(!is_submittable_branch_name("feat/"));
    assert!(!is_submittable_branch_name("  feat/  "));
    assert!(!is_submittable_branch_name("feat/sub/"));

    assert!(is_submittable_branch_name("feat/login"));
    assert!(is_submittable_branch_name("  feat/login  "));
    assert!(is_submittable_branch_name("main"));
}

/// Remote members are resolved without their remote prefix, which is the form
/// `git push --delete` takes.
#[gpui::test]
fn branch_group_delete_resolves_remote_members_without_the_remote_prefix(
    cx: &mut gpui::TestAppContext,
) {
    let names =
        branch_group_delete_confirm_names(cx, BranchSection::Remote, Some("origin"), "feat", "");
    assert_eq!(names, vec!["feat/a".to_string()]);
}

/// The current branch is excluded when the entry fires, not just when the label
/// is rendered — otherwise the count would be honest and the delete would not.
#[gpui::test]
fn branch_group_delete_excludes_the_current_branch_at_resolution_time(
    cx: &mut gpui::TestAppContext,
) {
    let names = branch_group_delete_confirm_names_with_head(
        cx,
        BranchSection::Local,
        None,
        "feat",
        "",
        "feat/a",
        |_| {},
    );

    assert_eq!(
        names,
        vec!["feat/b/c".to_string()],
        "the checked-out branch must not reach the confirm"
    );
}

/// A remote group is not constrained by the local HEAD: a remote-tracking ref
/// with the same name as the checked-out branch is still deletable.
#[gpui::test]
fn branch_group_delete_keeps_a_remote_member_matching_the_current_branch(
    cx: &mut gpui::TestAppContext,
) {
    let names = branch_group_delete_confirm_names_with_head(
        cx,
        BranchSection::Remote,
        Some("origin"),
        "feat",
        "",
        "feat/a",
        |_| {},
    );

    assert_eq!(names, vec!["feat/a".to_string()]);
}

/// Renames `old_name` onto `main` (which always exists) and waits for the
/// collision dialog. `worktrees` is what the repo lists before the prompt opens.
fn open_rename_collision_prompt<'cx>(
    cx: &'cx mut gpui::TestAppContext,
    label: &str,
    old_name: &str,
    worktrees: Vec<gitcomet_core::domain::Worktree>,
) -> (
    gpui::Entity<GitCometView>,
    &'cx mut gpui::VisualTestContext,
    Arc<TrackingRepo>,
    AppStore,
) {
    let (store, events, repo, _workdir) = create_tracking_store(label);
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    repo.add_branch(old_name);
    let expect_listed_worktrees = worktrees.len();
    repo.set_worktrees(worktrees);
    store.dispatch(Msg::RefreshBranches { repo_id });
    store.dispatch(Msg::LoadWorktrees { repo_id });
    wait_until("branches and worktrees to load", || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|state| state.id == repo_id)
            .is_some_and(|state| {
                matches!(
                    &state.branches,
                    Loadable::Ready(branches) if branches.iter().any(|branch| branch.name == old_name)
                ) && matches!(
                    &state.worktrees,
                    Loadable::Ready(worktrees) if worktrees.len() == expect_listed_worktrees
                )
            })
    });

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    let old_name = old_name.to_string();
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::RenameBranchPrompt {
                        repo_id,
                        name: old_name.clone(),
                        is_current_branch: false,
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("main", cx));
                host.submit_rename_branch(window, cx);
            });
        });
    });
    wait_for_branch_exists_prompt(&store, &view, cx);

    let kind = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        matches!(
            kind,
            Some(PopoverKind::BranchExistsPrompt {
                ref name,
                ref target,
                operation: BranchExistsPromptOperation::RenameBranch { old_name: ref old },
                ..
            }) if name == "main" && target == &old_name && old == &old_name
        ),
        "expected the rename collision dialog, got {kind:?}"
    );
    assert_eq!(repo.actions(), vec![format!("rename:{old_name}:main")]);

    (view, cx, repo, store)
}

#[gpui::test]
fn rename_branch_prompt_existing_name_opens_collision_dialog(cx: &mut gpui::TestAppContext) {
    let (view, cx, _repo, store) =
        open_rename_collision_prompt(cx, "rename-collision-dialog", "old", Vec::new());

    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let snapshot = store.snapshot();
    let repo_state = snapshot
        .repos
        .iter()
        .find(|state| state.id == repo_id)
        .expect("active repo state");
    assert!(
        !repo_state
            .feedback
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("already exists")),
        "a collision is a prompt, not an error banner: {:?}",
        repo_state.feedback.diagnostics
    );
    assert!(
        cx.debug_bounds("branch_exists_worktree_note").is_none(),
        "no worktree note when no other worktree holds the branch"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()));
    wait_until("rename collision prompt cancellation", || {
        store.snapshot().branch_exists_prompt.is_none()
    });
}

#[gpui::test]
fn rename_collision_dialog_overwrite_dispatches_force_rename(cx: &mut gpui::TestAppContext) {
    let (view, cx, repo, _store) =
        open_rename_collision_prompt(cx, "rename-collision-overwrite", "old", Vec::new());

    click_debug_selector(cx, "branch_exists_overwrite");
    wait_until("forced rename repo action", || {
        repo.actions()
            == vec![
                "rename:old:main".to_string(),
                "rename-force:old:main".to_string(),
            ]
    });
    assert!(!cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()));
}

#[gpui::test]
fn rename_collision_dialog_checkout_existing_checks_out_target(cx: &mut gpui::TestAppContext) {
    let (view, cx, repo, _store) =
        open_rename_collision_prompt(cx, "rename-collision-checkout", "old", Vec::new());

    click_debug_selector(cx, "branch_exists_checkout_existing");
    wait_until("existing branch checkout", || {
        repo.actions() == vec!["rename:old:main".to_string(), "checkout:main".to_string()]
    });
    assert!(!cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()));
}

#[gpui::test]
fn branch_exists_dialog_notes_worktree_holding_the_branch(cx: &mut gpui::TestAppContext) {
    let worktrees = vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/gitcomet-ui-other-worktree"),
        head: None,
        branch: Some("main".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
    }];
    let (_view, cx, _repo, _store) =
        open_rename_collision_prompt(cx, "rename-collision-worktree-note", "old", worktrees);

    assert!(
        cx.debug_bounds("branch_exists_worktree_note").is_some(),
        "expected the dialog to say the branch lives in another worktree"
    );
}

#[gpui::test]
fn remote_root_menu_expands_and_collapses_only_its_remote(cx: &mut gpui::TestAppContext) {
    for remote in ["origin", "team/origin"] {
        for collapsed in [true, false] {
            let own = [
                branch_sidebar::remote_header_storage_key(remote),
                branch_sidebar::remote_group_storage_key(remote, "feat"),
                branch_sidebar::remote_group_storage_key(remote, "feat/b"),
                branch_sidebar::remote_group_storage_key(remote, "features"),
            ];
            let others = [
                "group:local:feat",
                "group:remote:upstream:feat",
                "group:remote-header:upstream",
            ];
            let seed: Vec<&str> = others
                .iter()
                .copied()
                .chain(own.iter().filter(|_| !collapsed).map(String::as_str))
                .collect();
            let (keys, _) = activate_sidebar_action_with(
                cx,
                &[],
                "only one matching branch",
                &seed,
                |host, cx| {
                    let menu = host
                        .context_menu_model(
                            &PopoverKind::remote(
                                RepoId(83),
                                RemotePopoverKind::Menu {
                                    name: remote.into(),
                                },
                            ),
                            cx,
                        )
                        .unwrap();
                    branch_group_entry_action(
                        &menu,
                        if collapsed {
                            "Collapse all"
                        } else {
                            "Expand all"
                        },
                    )
                },
            );
            for key in &own {
                assert_eq!(keys.contains(key), collapsed, "{key}: {keys:?}");
            }
            for key in others {
                assert!(keys.contains(key), "unrelated group changed: {key}");
            }
            assert_eq!(
                keys.len(),
                others.len() + if collapsed { own.len() } else { 0 }
            );
        }
    }
}

#[gpui::test]
fn branch_group_menu_pin_action_persists_the_group_key(cx: &mut gpui::TestAppContext) {
    for (section, remote, expected) in [
        (BranchSection::Local, None, "group:local:feat"),
        (
            BranchSection::Remote,
            Some("team/origin"),
            "group:remote:team/origin:feat",
        ),
    ] {
        let (_, pins) = activate_sidebar_action_with(cx, &[], "", &[], |host, cx| {
            let menu = host
                .context_menu_model(
                    &PopoverKind::BranchGroupMenu {
                        collapsed: false,
                        repo_id: RepoId(83),
                        section,
                        remote: remote.map(str::to_owned),
                        path: "feat".into(),
                    },
                    cx,
                )
                .unwrap();
            branch_group_entry_action(&menu, "Pin group")
        });
        assert_eq!(pins, BTreeSet::from([expected.to_owned()]));
    }
}

#[gpui::test]
fn pinned_branch_group_actions_use_the_shared_branch_filter(cx: &mut gpui::TestAppContext) {
    let local = branch_group_delete_confirm_names_with_head(
        cx,
        BranchSection::Local,
        None,
        "feat",
        "b/c",
        "main",
        |_| {},
    );
    assert_eq!(local, vec!["feat/b/c".to_string()]);
    let remote = branch_group_delete_confirm_names_with_head(
        cx,
        BranchSection::Remote,
        Some("origin"),
        "feat",
        "origin/feat/",
        "main",
        |_| {},
    );
    assert_eq!(remote, vec!["feat/a".to_string()]);
}
