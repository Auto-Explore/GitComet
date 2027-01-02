//! A commit in a submodule tab that its parent's tab records too, pushed
//! submodule first so the parent never publishes a commit others cannot
//! fetch.

use super::{AppState, CommitRequest, RepoId};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CommitOperationOutcome, CommitPushGuard, GitHooks};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The open tab of the worktree a submodule tab is checked out in, and the
/// submodule's path there.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SubmoduleParentTab {
    pub parent: RepoId,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkedCommitStage {
    CommitChild,
    RecordInParent,
    PushChild,
    PushParent,
    /// The submodule push failed; the push stopped prompt waits for a choice.
    PushStopped,
    /// Pulling the submodule before pushing again.
    ReconcileChild {
        rebase: bool,
    },
    /// Recording the rebased submodule commit in the parent's commit.
    RerecordInParent,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkedCommit {
    pub push_plan: Option<Arc<super::CommitPushPlan>>,
    pub child: RepoId,
    pub parent: RepoId,
    /// The submodule's path in the parent.
    pub path: PathBuf,
    pub parent_message: String,
    pub push: bool,
    /// The commit's hooks choice, kept by the recording commit and the pushes.
    pub hooks: GitHooks,
    pub stage: LinkedCommitStage,
    /// The submodule commit, until a pull rewrites or merges it.
    pub child_commit: Option<CommitOperationOutcome>,
    /// The parent commit that records the submodule.
    pub parent_commit: Option<CommitOperationOutcome>,
}

impl LinkedCommit {
    pub(crate) fn reconciling(&self, repo_id: RepoId) -> bool {
        self.child == repo_id && matches!(self.stage, LinkedCommitStage::ReconcileChild { .. })
    }

    pub(crate) fn push_guard(&self, repo_id: RepoId, head: Option<&CommitId>) -> CommitPushGuard {
        let Some(plan) = &self.push_plan else {
            return CommitPushGuard::Disabled;
        };
        let mut guard = plan.guard(repo_id);
        if let (CommitPushGuard::Expected(push), Some(head)) = (&mut guard, head) {
            Arc::make_mut(push).local_head = Some(head.clone());
        }
        guard
    }

    /// The repository a pushing stage pushes.
    pub fn pushing(&self) -> Option<RepoId> {
        match self.stage {
            LinkedCommitStage::PushChild => Some(self.child),
            LinkedCommitStage::PushParent => Some(self.parent),
            _ => None,
        }
    }

    pub fn new(
        child: RepoId,
        tab: SubmoduleParentTab,
        request: &CommitRequest,
        parent_message: &str,
    ) -> Self {
        let parent_message = match parent_message.trim() {
            "" => default_parent_message(&tab.path, &request.message),
            message => message.to_string(),
        };
        Self {
            child,
            parent: tab.parent,
            path: tab.path,
            parent_message,
            push: request.push_after_commit,
            push_plan: request.push_plan.clone(),
            hooks: request.hooks,
            stage: LinkedCommitStage::CommitChild,
            child_commit: None,
            parent_commit: None,
        }
    }
}

/// The parent message a recording commit starts from: the submodule's path
/// and the first line of the submodule commit's message.
pub fn default_parent_message(path: &Path, child_message: &str) -> String {
    match child_message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        Some(subject) => format!("Update {}: {subject}", path.display()),
        None => format!("Update {}", path.display()),
    }
}

/// What a recording commit in the parent does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SubmoduleRecord {
    New {
        message: String,
        guard: CommitPushGuard,
    },
    /// Re-records the submodule in `expected`, which must still be HEAD,
    /// keeping its message.
    Amend {
        expected: CommitId,
        guard: CommitPushGuard,
    },
}

/// The submodule push of a linked commit failed, so the parent's push waits.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct LinkedPushPrompt {
    pub generation: u64,
    pub child: RepoId,
    pub parent: RepoId,
    pub error: String,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LinkedPushChoice {
    KeepLocal,
    /// Pull the submodule with a rebase, record the rebased commit in the
    /// parent's unpushed commit, and push both again.
    Rebase,
    /// Pull the submodule with a merge and push both again.
    Merge,
}

impl AppState {
    /// The parent a commit in `child`'s tab can be recorded in: the nearest
    /// superproject, while its tab is open. A farther one cannot record a
    /// commit inside another submodule.
    pub fn submodule_parent_tab(&self, child: RepoId) -> Option<SubmoduleParentTab> {
        let child = self.repos.iter().find(|repo| repo.id == child)?;
        if !child.is_submodule() {
            return None;
        }
        let nearest = child.superprojects.first()?;
        let parent = self.repos.iter().find(|repo| {
            repo.spec.workdir == *nearest && repo.can_identify_checkout() && !repo.is_bare()
        })?;
        let path = child.spec.workdir.strip_prefix(&parent.spec.workdir).ok()?;
        (!path.as_os_str().is_empty()).then(|| SubmoduleParentTab {
            parent: parent.id,
            path: path.to_path_buf(),
        })
    }
}
