//! Who a commit made now would be from.
use crate::model::{AppState, LoadKind, Loadable, RepoId, RepoState};
use crate::msg::{Effect, ReferenceEffect};
use gitcomet_core::commit_identity::CommitAuthors;
use gitcomet_core::error::{Error, ErrorKind};

/// Asked for after each HEAD-branch load: that runs whenever HEAD, an operation
/// or the configuration changes, and tells a bare repository from others first.
/// A tab switch that loads nothing else asks too.
pub(super) fn request(repo: &mut RepoState, resolver_installed: bool) -> Option<Effect> {
    if resolver_installed
        || repo.is_bare()
        || repo.backend_parked
        || !matches!(repo.open, Loadable::Ready(()))
    {
        return None;
    }
    // In the background: nothing waits for it, so the tab shows no spinner.
    repo.loads_in_flight
        .request_background(LoadKind::CommitAuthors)
        .then_some(Effect::References(ReferenceEffect::LoadCommitAuthors {
            repo_id: repo.id,
        }))
}

pub(super) fn loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<CommitAuthors, Error>,
) -> Vec<Effect> {
    let resolver_installed = state.commit_identity_resolver_installed;
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    match result {
        _ if resolver_installed => {}
        Ok(authors) => repo.set_commit_authors(Some(authors)),
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => {}
        // Advisory: a commit reports its own failure.
        Err(_) => repo.set_commit_authors(None),
    }
    if !repo.loads_in_flight.finish(LoadKind::CommitAuthors) {
        return Vec::new();
    }
    // A load was queued meanwhile. Free its slot and ask again, since a
    // resolver may have come since.
    repo.loads_in_flight.finish(LoadKind::CommitAuthors);
    request(repo, resolver_installed).into_iter().collect()
}

pub(super) fn resolver_changed(state: &mut AppState, installed: bool) -> Vec<Effect> {
    state.commit_identity_resolver_installed = installed;
    state
        .repos
        .iter_mut()
        .filter_map(|repo| {
            if installed {
                repo.set_commit_authors(None);
            }
            request(repo, installed)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::{InternalMsg, Msg};
    use crate::store::repository_runtime::RepositoryRuntimes;
    use gitcomet_core::commit_identity::{CommitIdentity, CommitIdentityState};
    use gitcomet_core::domain::RepoSpec;
    use std::sync::atomic::AtomicU64;

    const REPO: RepoId = RepoId(1);

    struct Store {
        state: AppState,
        repos: RepositoryRuntimes,
    }

    impl Store {
        fn new() -> Self {
            let mut state = AppState::test_default();
            let mut repo = RepoState::new_opening(
                REPO,
                RepoSpec {
                    workdir: "repo".into(),
                },
            );
            repo.open = Loadable::Ready(());
            state.repos.push(repo);
            Self {
                state,
                repos: RepositoryRuntimes::default(),
            }
        }

        /// How many author loads the message starts.
        fn reduce(&mut self, message: Msg) -> usize {
            super::super::reduce(
                &mut self.repos,
                &AtomicU64::new(2),
                &mut self.state,
                message,
            )
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::References(ReferenceEffect::LoadCommitAuthors { repo_id: REPO })
                )
            })
            .count()
        }

        fn head_loaded(&mut self) -> usize {
            self.reduce(Msg::Internal(InternalMsg::HeadBranchLoaded {
                repo_id: REPO,
                result: Ok("main".into()),
            }))
        }

        fn authors_loaded(&mut self, result: Result<CommitAuthors, Error>) -> usize {
            self.reduce(Msg::Internal(InternalMsg::CommitAuthorsLoaded {
                repo_id: REPO,
                result,
            }))
        }

        fn repo(&self) -> &RepoState {
            &self.state.repos[0]
        }
    }

    fn authors(name: &str) -> CommitAuthors {
        let you = CommitIdentityState::Known(CommitIdentity {
            name: name.into(),
            email: "me@example.invalid".into(),
        });
        CommitAuthors {
            author: you.clone(),
            committer: you,
            picked: None,
            amended: None,
        }
    }

    #[test]
    fn overlapping_loads_end_on_the_newer_answer() {
        let mut store = Store::new();
        assert_eq!(store.head_loaded(), 1);
        assert!(!store.repo().loads_in_flight.any_foreground_in_flight());
        assert_eq!(store.head_loaded(), 0, "one load at a time");
        assert_eq!(store.authors_loaded(Ok(authors("old"))), 1, "then again");
        assert_eq!(store.authors_loaded(Ok(authors("new"))), 0);
        assert_eq!(
            store.repo().commit_authors.as_deref(),
            Some(&authors("new"))
        );
    }

    #[test]
    fn only_a_changed_answer_changes_the_revision() {
        let mut store = Store::new();
        store.authors_loaded(Ok(authors("me")));
        let shown = store.repo().commit_authors_rev;
        store.authors_loaded(Ok(authors("me")));
        store.authors_loaded(Err(Error::new(ErrorKind::Cancelled)));
        assert_eq!(store.repo().commit_authors_rev, shown);
        assert!(store.repo().commit_authors.is_some());

        store.authors_loaded(Err(Error::new(ErrorKind::Backend("broken".into()))));
        assert_ne!(store.repo().commit_authors_rev, shown);
        assert!(store.repo().commit_authors.is_none());
        assert!(store.state.notifications.is_empty());
    }

    #[test]
    fn a_bare_repository_loads_nothing() {
        let mut store = Store::new();
        store.state.repos[0].repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
        assert_eq!(store.head_loaded(), 0);
    }

    #[test]
    fn an_installed_resolver_clears_and_stops_the_load() {
        let mut store = Store::new();
        store.authors_loaded(Ok(authors("me")));
        assert_eq!(store.head_loaded(), 1);
        assert_eq!(store.head_loaded(), 0, "queued behind the first");
        let changed = |installed| Msg::CommitIdentityResolverChanged { installed };
        assert_eq!(store.reduce(changed(true)), 0);
        assert!(store.repo().commit_authors.is_none());

        assert_eq!(store.authors_loaded(Ok(authors("me"))), 0);
        assert!(store.repo().commit_authors.is_none(), "a late answer");
        assert_eq!(store.head_loaded(), 0);

        assert_eq!(store.reduce(changed(false)), 1);
    }
}
