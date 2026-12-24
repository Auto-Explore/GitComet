use gitcomet_core::domain::DiffArea;
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::{AppState, DiffState, RepoId, RepoLifetime, RepoState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) struct RepositoryBinding {
    repo_id: RepoId,
    position: usize,
    lifetime: RepoLifetime,
    session: Option<DiffViewId>,
}

impl RepositoryBinding {
    fn repository(self, state: &AppState) -> Option<&RepoState> {
        let repo = state
            .repos
            .get(self.position)
            .filter(|repo| repo.id == self.repo_id && repo.lifetime_id() == self.lifetime)?;
        if self
            .session
            .is_some_and(|view| !repo.diff_sessions.contains_key(&view))
        {
            return None;
        }
        Some(repo)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum DiffSourceId {
    Repository(RepoId),
    Snapshot,
}

impl From<RepoId> for DiffSourceId {
    fn from(value: RepoId) -> Self {
        Self::Repository(value)
    }
}

#[derive(Clone)]
pub(in crate::view) enum DiffPaneInput {
    Repository {
        state: Arc<AppState>,
        binding: Option<RepositoryBinding>,
    },
    Snapshot {
        state: Arc<DiffState>,
        path: PathBuf,
    },
}

impl DiffPaneInput {
    pub fn snapshot(
        path: PathBuf,
        patch: Option<Arc<gitcomet_core::domain::Diff>>,
        file: Option<Arc<gitcomet_core::domain::FileDiffText>>,
        revision: u64,
    ) -> Self {
        use gitcomet_core::domain::DiffTarget;
        use gitcomet_state::model::Loadable;
        let target = patch
            .as_ref()
            .map(|patch| patch.target.clone())
            .unwrap_or_else(|| DiffTarget::working_tree(path.clone(), DiffArea::Unstaged));
        Self::from_snapshot(
            path,
            DiffState {
                diff_target: Some(target),
                diff: patch.map(Loadable::Ready).unwrap_or(Loadable::NotLoaded),
                diff_file: Loadable::Ready(file),
                ..Default::default()
            },
            revision,
        )
    }

    pub fn from_snapshot(path: PathBuf, state: DiffState, revision: u64) -> Self {
        Self::Snapshot {
            state: Arc::new(DiffState {
                diff_target_rev: revision,
                diff_state_rev: revision,
                diff_rev: revision,
                diff_file_rev: revision,
                ..state
            }),
            path,
        }
    }

    /// A hosted patch can name a single file without supplying either text.
    /// Only the lines in the patch are available in that case.
    pub(super) fn is_patch_only_snapshot(&self) -> bool {
        use gitcomet_state::model::Loadable;
        matches!(self, Self::Snapshot { state, .. }
            if matches!(state.diff, Loadable::Ready(_))
                && matches!(state.diff_file, Loadable::Ready(None)))
    }

    #[cfg(test)]
    pub fn selected(state: Arc<AppState>) -> Self {
        Self::selected_with_index(state, &Default::default())
    }

    pub fn selected_with_index(state: Arc<AppState>, index: &crate::view::ActiveRepoIndex) -> Self {
        let binding = index.position(&state).map(|position| RepositoryBinding {
            repo_id: state.repos[position].id,
            position,
            lifetime: state.repos[position].lifetime_id(),
            session: None,
        });
        Self::Repository { state, binding }
    }

    pub fn session(state: Arc<AppState>, binding: crate::view::pane_store::DiffBinding) -> Self {
        let checked = binding
            .repository_with_index(&state)
            .map(|(position, repo)| RepositoryBinding {
                repo_id: repo.id,
                position,
                lifetime: repo.lifetime_id(),
                session: Some(binding.view),
            });
        Self::Repository {
            state,
            binding: checked,
        }
    }

    pub fn repository_state(&self) -> Option<&Arc<AppState>> {
        match self {
            Self::Repository { state, .. } => Some(state),
            Self::Snapshot { .. } => None,
        }
    }

    pub fn repository(&self) -> Option<&RepoState> {
        match self {
            Self::Repository { state, binding } => (*binding)?.repository(state),
            Self::Snapshot { .. } => None,
        }
    }

    pub fn diff(&self) -> Option<&DiffState> {
        match self {
            Self::Repository { binding, .. } => {
                let repo = self.repository()?;
                match (*binding)?.session {
                    Some(view) => Some(&repo.diff_sessions.get(&view)?.diff_state),
                    None => Some(&repo.diff_state),
                }
            }
            Self::Snapshot { state, .. } => Some(state),
        }
    }

    pub fn source_id(&self) -> Option<DiffSourceId> {
        match self {
            Self::Repository { .. } => self
                .repository()
                .map(|repo| DiffSourceId::Repository(repo.id)),
            Self::Snapshot { .. } => Some(DiffSourceId::Snapshot),
        }
    }

    pub fn present_file_side(&self) -> Option<gitcomet_core::domain::DiffPreviewTextSide> {
        if let Self::Repository {
            binding: Some(binding),
            ..
        } = self
            && let Some(view) = binding.session
        {
            return self
                .repository()?
                .diff_sessions
                .get(&view)?
                .present_file_side();
        }
        self.diff()?.one_sided_side
    }

    pub fn workdir(&self) -> Option<&Path> {
        match self {
            Self::Repository { binding, .. } => {
                let repo = self.repository()?;
                Some(
                    (*binding)?
                        .session
                        .and_then(|view| repo.diff_sessions.get(&view))
                        .and_then(|session| session.worktree())
                        .unwrap_or(&repo.spec.workdir),
                )
            }
            // A snapshot already supplies its complete path relative to the current directory.
            Self::Snapshot { .. } => Some(Path::new("")),
        }
    }

    /// Status belongs to the main checkout; a linked session does not share it.
    pub fn status_entry_for_path(
        &self,
        area: DiffArea,
        path: &Path,
    ) -> Option<&gitcomet_core::domain::FileStatus> {
        let repo = self.repository()?;
        if self.shows_linked_worktree() {
            return None;
        }
        repo.status_entry_for_path(area, path)
    }

    pub fn shows_linked_worktree(&self) -> bool {
        let Self::Repository {
            binding: Some(binding),
            ..
        } = self
        else {
            return false;
        };
        self.repository()
            .and_then(|repo| repo.diff_sessions.get(&binding.session?))
            .is_some_and(|session| session.worktree().is_some())
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Repository {
                    state: a,
                    binding: a_binding,
                },
                Self::Repository {
                    state: b,
                    binding: b_binding,
                },
            ) => a_binding == b_binding && Arc::ptr_eq(a, b),
            (
                Self::Snapshot {
                    state: a,
                    path: a_path,
                },
                Self::Snapshot {
                    state: b,
                    path: b_path,
                },
            ) => a_path == b_path && Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::DiffRenderer;
    use super::*;

    #[test]
    fn repository_input_keeps_the_original_snapshot_and_checks_its_lifetime() {
        let repo = RepoState::new_opening(
            RepoId(71),
            gitcomet_core::domain::RepoSpec {
                workdir: PathBuf::from("/repository"),
            },
        );
        let state = Arc::new(AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        });
        let input = DiffPaneInput::selected(state.clone());
        assert!(Arc::ptr_eq(input.repository_state().unwrap(), &state));
        assert!(std::ptr::eq(input.repository().unwrap(), &state.repos[0]));
        assert!(std::ptr::eq(
            input.diff().unwrap(),
            &state.repos[0].diff_state
        ));
        let DiffPaneInput::Repository {
            binding: Some(binding),
            ..
        } = input
        else {
            panic!("selected repository")
        };
        let replacement = RepoState::new_opening(binding.repo_id, state.repos[0].spec.clone());
        let reopened = Arc::new(AppState {
            active_repo: Some(replacement.id),
            repos: vec![replacement],
            ..AppState::test_default()
        });
        let stale = DiffPaneInput::Repository {
            state: reopened,
            binding: Some(binding),
        };
        assert!(stale.repository().is_none());
        assert!(stale.diff().is_none());
        assert!(stale.workdir().is_none());
        let closed_session = DiffPaneInput::Repository {
            state,
            binding: Some(RepositoryBinding {
                session: Some(DiffViewId::next()),
                ..binding
            }),
        };
        assert!(closed_session.repository().is_none());
        assert!(closed_session.diff().is_none());
    }

    #[test]
    fn snapshot_identity_includes_its_path_and_revision_without_a_repository() {
        let state = Arc::new(DiffState::default());
        let first = DiffPaneInput::Snapshot {
            state: state.clone(),
            path: "first.rs".into(),
        };
        let second = DiffPaneInput::Snapshot {
            state: state.clone(),
            path: "second.rs".into(),
        };
        assert!(first.repository_state().is_none());
        assert!(first.repository().is_none());
        assert!(std::ptr::eq(first.diff().unwrap(), state.as_ref()));
        assert!(!first.same_snapshot(&second));
        assert_ne!(
            DiffRenderer::notify_fingerprint_for(&first),
            DiffRenderer::notify_fingerprint_for(&second)
        );
        let changed = DiffPaneInput::Snapshot {
            state: Arc::new(DiffState {
                diff_file_rev: 1,
                ..Default::default()
            }),
            path: "first.rs".into(),
        };
        assert_ne!(
            DiffRenderer::notify_fingerprint_for(&first),
            DiffRenderer::notify_fingerprint_for(&changed)
        );
    }

    #[test]
    fn the_unselected_commit_badge_moves_the_fingerprint() {
        let mut base = RepoState::new_opening(
            RepoId(72),
            gitcomet_core::domain::RepoSpec {
                workdir: PathBuf::from("/repository"),
            },
        );
        base.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::commit(
            gitcomet_core::domain::CommitId("a".into()),
            PathBuf::from("a.rs"),
        ));
        let input = |selected: &str, follow: bool| {
            let mut repo = base.clone();
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(selected.into()));
            repo.history_state.pending_diff_follow =
                follow.then(|| gitcomet_state::model::PendingDiffFollow {
                    commit_id: gitcomet_core::domain::CommitId(selected.into()),
                    diff_target_rev: 0,
                    stage: gitcomet_state::model::DiffFollowStage::AwaitingDetails,
                    target: gitcomet_state::model::DiffFollowTarget::SameFile,
                });
            DiffRenderer::notify_fingerprint_for(&DiffPaneInput::selected(Arc::new(AppState {
                active_repo: Some(repo.id),
                repos: vec![repo],
                ..AppState::test_default()
            })))
        };
        assert_ne!(input("a", false), input("b", false), "the badge appears");
        assert_eq!(
            input("a", false),
            input("b", true),
            "no badge while the diff waits to follow"
        );
        assert_eq!(
            input("b", false),
            input("c", false),
            "only the badge's presence repaints, not each selection"
        );
    }
}
