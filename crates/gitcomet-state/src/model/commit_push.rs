use super::{AppState, LargeFileSettings, RepoId, RepoLifetime, RepoState};
use gitcomet_core::branch_ops::PushHead;
use gitcomet_core::services::CommitPushGuard;
use std::sync::Arc;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitPushRepo {
    pub repo_id: RepoId,
    pub opening: RepoLifetime,
    pub guard: CommitPushGuard,
    warn: bool,
}

impl CommitPushRepo {
    fn new(repo: &RepoState, settings: &LargeFileSettings) -> Self {
        let (guard, warn) = if !repo.default_branch_warning_enabled()
            || repo.annex_takes_over_pull_push(settings)
        {
            (CommitPushGuard::Disabled, false)
        } else if let Some(local) = repo.current_local_branch()
            && let Some(destination) = local.configured_upstream()
        {
            let warn = repo.warns_on_default_branch_push(
                &local.name,
                &destination.remote,
                &destination.branch,
            );
            // The branch list can trail a commit, and the new commit moves
            // the tip anyway, so the plan names the branch only.
            let push = repo.push_head_target(local, None, destination.clone(), false);
            (CommitPushGuard::Expected(Arc::new(push)), warn)
        } else {
            (CommitPushGuard::CheckDefault, false)
        };
        Self {
            repo_id: repo.id,
            opening: repo.lifetime_id(),
            guard,
            warn,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitPushPlan {
    pub current: CommitPushRepo,
    pub parent: Option<CommitPushRepo>,
}

impl CommitPushPlan {
    pub fn capture(state: &AppState, repo_id: RepoId, linked: bool) -> Option<Self> {
        let target = |repo_id| {
            let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
            Some(CommitPushRepo::new(repo, &state.large_file_settings))
        };
        let parent = if linked {
            Some(target(state.submodule_parent_tab(repo_id)?.parent)?)
        } else {
            None
        };
        Some(Self {
            current: target(repo_id)?,
            parent,
        })
    }

    pub fn warnings(&self) -> impl Iterator<Item = (RepoId, &PushHead)> {
        std::iter::once(&self.current)
            .chain(&self.parent)
            .filter_map(|repo| {
                if let CommitPushGuard::Expected(push) = &repo.guard
                    && repo.warn
                {
                    Some((repo.repo_id, push.as_ref()))
                } else {
                    None
                }
            })
    }

    pub fn confirm(&mut self) {
        for repo in std::iter::once(&mut self.current).chain(&mut self.parent) {
            if repo.warn
                && let CommitPushGuard::Expected(push) = &mut repo.guard
            {
                Arc::make_mut(push).check_default_branch = false;
            }
        }
    }

    pub(crate) fn guard(&self, repo_id: RepoId) -> CommitPushGuard {
        if let Some(parent) = &self.parent
            && parent.repo_id == repo_id
        {
            return parent.guard.clone();
        }
        self.current.guard.clone()
    }
}
