//! Whether one commit of the current branch can be folded or dropped.

use super::{Loadable, RepoState};
use gitcomet_core::domain::{CommitId, FileStatusKind};
use gitcomet_core::services::CommitRewrite;
use gitcomet_core::squash::FirstParentPosition;

/// What a fold or drop will do, for the dialog that asks first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitRewritePlan {
    /// The commit before the rewritten one.
    pub parent: CommitId,
    /// How many commits above it are replayed.
    pub later_commits: usize,
    /// The upstream (`origin/main`) that already has a commit this replaces.
    pub published_on: Option<String>,
}

/// Why a commit's place in the history keeps it from being folded or dropped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitRewriteBlocker {
    /// Not in the current branch's loaded history.
    NotInHistory,
    /// A merge lies between the commit and HEAD.
    BelowMerge,
    Merge,
    Root,
    /// The commit before it is not loaded, as at a shallow boundary.
    ParentNotLoaded,
    /// The commit before it is the root or a merge.
    ParentNotFoldable,
}

impl CommitRewriteBlocker {
    fn reason(self) -> &'static str {
        match self {
            Self::NotInHistory => {
                "Only commits in the current branch's loaded history can be rewritten."
            }
            Self::BelowMerge => "A merge after this commit keeps it from being rewritten.",
            Self::Merge => "A merge commit cannot be folded or dropped.",
            Self::Root => "The first commit cannot be folded or dropped.",
            Self::ParentNotLoaded => "The commit before this one is not loaded.",
            Self::ParentNotFoldable => "Nothing can be folded into the first commit or a merge.",
        }
    }
}

/// Why `git rebase` would not run in the checkout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeBlocker {
    StatusLoading,
    StatusFailed,
    UncommittedChanges,
}

impl RepoState {
    /// What folding or dropping the commit would do, whether or not it can run
    /// right now. `position` is the commit's first-parent position. Rendering
    /// passes the prepared one, since finding it can walk the whole history.
    pub fn commit_rewrite_plan(
        &self,
        commit_id: &CommitId,
        rewrite: CommitRewrite,
        position: FirstParentPosition,
    ) -> Result<CommitRewritePlan, CommitRewriteBlocker> {
        let distance = match position {
            FirstParentPosition::Linear { distance } => distance,
            FirstParentPosition::BelowMerge => return Err(CommitRewriteBlocker::BelowMerge),
            FirstParentPosition::NotFound => return Err(CommitRewriteBlocker::NotInHistory),
        };
        let parents = self
            .loaded_parents(commit_id)
            .ok_or(CommitRewriteBlocker::NotInHistory)?;
        let parent = match parents.as_slice() {
            [] => return Err(CommitRewriteBlocker::Root),
            [parent] => parent.clone(),
            _ => return Err(CommitRewriteBlocker::Merge),
        };
        let grandparents = self
            .loaded_parents(&parent)
            .ok_or(CommitRewriteBlocker::ParentNotLoaded)?;
        // A fold replaces the commit before it too.
        let deepest = match rewrite {
            CommitRewrite::Fold if grandparents.len() != 1 => {
                return Err(CommitRewriteBlocker::ParentNotFoldable);
            }
            CommitRewrite::Fold => distance + 1,
            CommitRewrite::Drop => distance,
        };
        Ok(CommitRewritePlan {
            parent,
            later_commits: distance,
            published_on: self.published_upstream(deepest),
        })
    }

    /// Why the commit cannot be folded or dropped right now.
    pub fn commit_rewrite_disabled_reason(
        &self,
        commit_id: &CommitId,
        rewrite: CommitRewrite,
        position: FirstParentPosition,
    ) -> Option<&'static str> {
        if self.is_bare() {
            return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
        }
        if let Some(reason) = history_rewrite_disabled_reason(self) {
            return Some(reason);
        }
        let plan = match self.commit_rewrite_plan(commit_id, rewrite, position) {
            Ok(plan) => plan,
            Err(blocker) => return Some(blocker.reason()),
        };
        // Folding HEAD touches neither the index nor the files.
        if rewrite == CommitRewrite::Fold && plan.later_commits == 0 {
            return None;
        }
        self.worktree_rewrite_blocker()
            .map(|blocker| match blocker {
                WorktreeBlocker::StatusLoading | WorktreeBlocker::StatusFailed => {
                    file_status_unavailable_reason(self)
                }
                WorktreeBlocker::UncommittedChanges => "Commit or stash your changes first.",
            })
    }

    /// Changes `git rebase` refuses to run over, or a status not known yet.
    /// Untracked files don't count.
    pub fn worktree_rewrite_blocker(&self) -> Option<WorktreeBlocker> {
        let (Some(unstaged), Some(staged)) =
            (self.worktree_status_entries(), self.staged_status_entries())
        else {
            let failed = matches!(self.worktree_status, Loadable::Error(_))
                || matches!(self.staged_status, Loadable::Error(_))
                || matches!(self.status, Loadable::Error(_));
            return Some(if failed {
                WorktreeBlocker::StatusFailed
            } else {
                WorktreeBlocker::StatusLoading
            });
        };
        let dirty = !staged.is_empty()
            || unstaged
                .iter()
                .any(|entry| entry.kind != FileStatusKind::Untracked);
        dirty.then_some(WorktreeBlocker::UncommittedChanges)
    }

    /// The current branch's upstream, as `remote/branch`, when it already has
    /// the commit `distance` first parents below HEAD. The `ahead` commits are
    /// those the upstream lacks; on a linear chain from HEAD they are its top
    /// commits, whether or not the branch is also behind, so the commit is
    /// published exactly when it sits at least `ahead` steps down. `None`
    /// without an upstream or a known divergence.
    pub fn published_upstream(&self, distance: usize) -> Option<String> {
        let Loadable::Ready(head) = &self.head_branch else {
            return None;
        };
        let Loadable::Ready(branches) = &self.branches else {
            return None;
        };
        let branch = branches.iter().find(|branch| branch.name == *head)?;
        let upstream = branch.upstream.as_ref()?;
        let ahead = match (&branch.divergence, &self.upstream_divergence) {
            (Some(divergence), _) | (None, Loadable::Ready(Some(divergence))) => divergence.ahead,
            _ => return None,
        };
        (distance >= ahead).then(|| format!("{}/{}", upstream.remote, upstream.branch))
    }
}

/// Why another Git operation keeps history from being rewritten.
pub fn history_rewrite_disabled_reason(repo: &RepoState) -> Option<&'static str> {
    if !repo.history_rewrite_busy() {
        None
    } else if repo.local_actions_in_flight > 0 {
        Some("Wait for the current Git operation to finish.")
    } else {
        Some("Finish or abort the current Git operation first.")
    }
}

/// Why an action waits on the file status.
pub fn file_status_unavailable_reason(repo: &RepoState) -> &'static str {
    if matches!(repo.status, Loadable::Error(_))
        || (repo.staged_status_entries().is_none()
            && matches!(repo.staged_status, Loadable::Error(_)))
        || (repo.worktree_status_entries().is_none()
            && matches!(repo.worktree_status, Loadable::Error(_)))
    {
        "File status could not be loaded. Refresh the repository."
    } else {
        "Wait for file status to load."
    }
}

#[cfg(test)]
mod tests {
    use super::super::history::reword_tests::{id, index, page};
    use super::*;
    use crate::model::RepoId;
    use gitcomet_core::domain::{
        Branch, FileStatus, RepoSpec, RepoStatus, Upstream, UpstreamDivergence,
    };
    use gitcomet_core::services::HistorySnapshot;
    use std::sync::Arc;

    /// 6 (HEAD) - 5 - 4 (merge of 3 and 9) - 3 - 2 - 1 (root); 7 is a side
    /// commit.
    const TOPOLOGY: &[(u8, &[u8])] = &[
        (7, &[2]),
        (6, &[5]),
        (5, &[4]),
        (4, &[3, 9]),
        (3, &[2]),
        (2, &[1]),
        (1, &[]),
    ];

    fn repo(topology: &[(u8, &[u8])], head: u8, indexed: bool) -> RepoState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "/tmp/commit-rewrite".into(),
            },
        );
        repo.head_branch = Loadable::Ready("HEAD".into());
        repo.detached_head_commit = Some(id(head));
        repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
        if indexed {
            repo.history_state.log_snapshot = Some(HistorySnapshot("one".into()));
            repo.history_state.indexed.index = Some(index("one", topology));
        } else {
            repo.set_log(Loadable::Ready(page(topology)));
        }
        repo
    }

    fn rewrite(
        repo: &RepoState,
        commit: u8,
        rewrite: CommitRewrite,
    ) -> Result<CommitRewritePlan, CommitRewriteBlocker> {
        let commit = id(commit);
        let position = repo.find_first_parent_position(&commit, repo.head_commit_id().as_ref());
        repo.commit_rewrite_plan(&commit, rewrite, position)
    }

    fn disabled(repo: &RepoState, commit: u8, rewrite: CommitRewrite) -> Option<&'static str> {
        let commit = id(commit);
        let position = repo.find_first_parent_position(&commit, repo.head_commit_id().as_ref());
        repo.commit_rewrite_disabled_reason(&commit, rewrite, position)
    }

    fn plan(parent: u8, later_commits: usize) -> Result<CommitRewritePlan, CommitRewriteBlocker> {
        Ok(CommitRewritePlan {
            parent: id(parent),
            later_commits,
            published_on: None,
        })
    }

    #[test]
    fn the_topology_decides_what_can_be_rewritten() {
        use CommitRewrite::{Drop, Fold};
        use CommitRewriteBlocker::*;
        for indexed in [false, true] {
            let on_merge = repo(TOPOLOGY, 6, indexed);
            for (commit, action, expected) in [
                (6, Drop, plan(5, 0)),
                (6, Fold, plan(5, 0)),
                (5, Drop, plan(4, 1)),
                (5, Fold, Err(ParentNotFoldable)),
                (4, Drop, Err(Merge)),
                (3, Drop, Err(BelowMerge)),
                (7, Drop, Err(NotInHistory)),
            ] {
                assert_eq!(
                    rewrite(&on_merge, commit, action),
                    expected,
                    "{commit} {action:?} indexed {indexed}"
                );
            }

            let linear = repo(TOPOLOGY, 3, indexed);
            for (commit, action, expected) in [
                (3, Fold, plan(2, 0)),
                (2, Drop, plan(1, 1)),
                (2, Fold, Err(ParentNotFoldable)),
                (1, Drop, Err(Root)),
                (1, Fold, Err(Root)),
            ] {
                assert_eq!(
                    rewrite(&linear, commit, action),
                    expected,
                    "{commit} {action:?} indexed {indexed}"
                );
            }

            // As at the end of a loaded page, or at a shallow boundary.
            let cut = repo(&TOPOLOGY[..5], 3, indexed);
            assert_eq!(rewrite(&cut, 3, Drop), Err(ParentNotLoaded));
        }
    }

    #[test]
    fn a_bare_or_busy_repository_and_uncommitted_changes_block() {
        use CommitRewrite::{Drop, Fold};
        let linear = || repo(&[(4, &[3]), (3, &[2]), (2, &[1]), (1, &[])], 4, false);
        assert_eq!(disabled(&linear(), 4, Drop), None);
        assert_eq!(
            disabled(&linear(), 1, Drop),
            Some(CommitRewriteBlocker::Root.reason())
        );

        let mut busy = linear();
        busy.local_actions_in_flight = 1;
        assert_eq!(
            disabled(&busy, 4, Fold),
            Some("Wait for the current Git operation to finish.")
        );
        // The dialog keeps saying what the action would do.
        assert_eq!(rewrite(&busy, 4, Fold), plan(3, 0));

        let mut bare = linear();
        bare.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
        assert_eq!(
            disabled(&bare, 4, Fold),
            Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE)
        );

        let file = |kind| {
            Arc::new(vec![FileStatus {
                path: "file".into(),
                kind,
                conflict: None,
                submodule: None,
            }])
        };
        let staged = RepoStatus {
            staged: file(FileStatusKind::Modified),
            ..Default::default()
        };
        let unstaged = |kind| RepoStatus {
            unstaged: file(kind),
            ..Default::default()
        };
        let changed = Some("Commit or stash your changes first.");
        for (status, reason) in [
            (Loadable::Ready(Arc::new(staged)), changed),
            (
                Loadable::Ready(Arc::new(unstaged(FileStatusKind::Modified))),
                changed,
            ),
            (
                Loadable::Ready(Arc::new(unstaged(FileStatusKind::Untracked))),
                None,
            ),
            (Loadable::Loading, Some("Wait for file status to load.")),
            (
                Loadable::Error("status".into()),
                Some("File status could not be loaded. Refresh the repository."),
            ),
        ] {
            let mut repo = linear();
            repo.status = status;
            assert_eq!(disabled(&repo, 4, Drop), reason);
            assert_eq!(disabled(&repo, 3, Fold), reason);
            assert_eq!(disabled(&repo, 4, Fold), None, "HEAD folds as it is");
        }
    }

    #[test]
    fn a_fold_warns_already_when_only_the_commit_before_it_is_published() {
        let mut repo = repo(&[(4, &[3]), (3, &[2]), (2, &[1]), (1, &[])], 4, false);
        repo.detached_head_commit = None;
        repo.head_branch = Loadable::Ready("main".into());
        let published = |repo: &mut RepoState, ahead, action| {
            repo.branches = Loadable::Ready(Arc::new(vec![Branch {
                name: "main".into(),
                target: id(4),
                upstream: Some(Upstream {
                    remote: "origin".into(),
                    branch: "main".into(),
                }),
                divergence: Some(UpstreamDivergence { ahead, behind: 0 }),
                publication: Default::default(),
                committed_at: None,
            }]));
            rewrite(repo, 4, action).unwrap().published_on.is_some()
        };
        // Two commits not pushed: 4 and the 3 it folds into.
        assert!(!published(&mut repo, 2, CommitRewrite::Fold));
        // One not pushed: 3 is on the upstream, 4 is not.
        assert!(published(&mut repo, 1, CommitRewrite::Fold));
        assert!(!published(&mut repo, 1, CommitRewrite::Drop));
        assert!(published(&mut repo, 0, CommitRewrite::Drop));
    }
}
