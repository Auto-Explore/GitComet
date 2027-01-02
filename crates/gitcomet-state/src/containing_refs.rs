//! The branches and tags that contain the selected commit, read on demand.
use crate::model::{Loadable, RepoId, RepoLoadEpoch, RepoState, Shared};
use gitcomet_core::domain::{Branch, CommitId, RemoteBranch, Tag};
use gitcomet_core::services::{CancellationToken, Result};
use rustc_hash::FxHashSet;
use std::sync::Arc;

/// A ref contains a commit exactly when its tip does, so Git's answer is a set
/// of tips. The lists are the ones it was asked for: a branch that moved since
/// has a tip the set does not know.
#[derive(Clone, Debug, Default)]
pub struct ContainingRefs {
    pub tips: Arc<FxHashSet<CommitId>>,
    pub branches: Shared<Vec<Branch>>,
    pub remote_branches: Shared<Vec<RemoteBranch>>,
    pub tags: Shared<Vec<Tag>>,
}

type RefLists<'a> = (
    &'a Shared<Vec<Branch>>,
    &'a Shared<Vec<RemoteBranch>>,
    &'a Shared<Vec<Tag>>,
);

#[derive(Clone, Debug, Default)]
pub(crate) enum ContainingRefsQuery {
    #[default]
    Idle,
    Running {
        epoch: RepoLoadEpoch,
        cancellation: CancellationToken,
    },
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ContainingRefsSource {
    pub(crate) commit_id: CommitId,
    branches_rev: u64,
    remote_branches_rev: u64,
    tags_rev: u64,
}

impl ContainingRefsSource {
    pub(crate) fn new(repo: &RepoState, commit_id: CommitId) -> Self {
        Self {
            commit_id,
            branches_rev: repo.branches_rev,
            remote_branches_rev: repo.remote_branches_rev,
            tags_rev: repo.tags_rev,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ContainingRefsState {
    /// Stays until the next answer when refs change.
    pub answer: Option<ContainingRefs>,
    pub rev: u64,
    pub(crate) query: ContainingRefsQuery,
    /// What `query` or `answer` was asked for.
    pub(crate) source: Option<ContainingRefsSource>,
    pub(crate) seq: u64,
}

impl ContainingRefsState {
    #[cfg(feature = "test-support")]
    pub fn answered_for_test(
        repo: &RepoState,
        commit_id: CommitId,
        tips: impl IntoIterator<Item = CommitId>,
    ) -> Self {
        let (branches, remote_branches, tags) = repo.containing_ref_lists().expect("ready lists");
        Self {
            answer: Some(ContainingRefs {
                tips: Arc::new(tips.into_iter().collect()),
                branches: branches.clone(),
                remote_branches: remote_branches.clone(),
                tags: tags.clone(),
            }),
            rev: repo.history_state.containing_refs.rev + 1,
            source: Some(ContainingRefsSource::new(repo, commit_id)),
            ..Self::default()
        }
    }

    pub(crate) fn cancel(&self) {
        if let ContainingRefsQuery::Running { cancellation, .. } = &self.query {
            cancellation.cancel();
        }
    }

    /// The load epoch moved: a running query's reply is dropped, so whoever
    /// shows the answer has to ask again.
    pub(crate) fn interrupt(&mut self) {
        if matches!(self.query, ContainingRefsQuery::Running { .. }) {
            self.cancel();
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub(crate) fn reset(&mut self) {
        // A retry can wait for a list with an old answer and no source.
        if self.source.is_none() && self.answer.is_none() {
            return;
        }
        self.cancel();
        *self = Self {
            rev: self.rev.wrapping_add(1),
            seq: self.seq,
            ..Self::default()
        };
    }
}

impl RepoState {
    /// Whether an open list of the refs that contain `commit_id` has something
    /// to ask for. A failure waits for the user to retry it.
    pub fn needs_containing_refs(&self, commit_id: &CommitId) -> bool {
        if matches!(self.tags, Loadable::NotLoaded) {
            return true;
        }
        let state = &self.history_state.containing_refs;
        let asked = state.source.as_ref();
        self.containing_ref_lists().is_some()
            && (asked != Some(&ContainingRefsSource::new(self, commit_id.clone()))
                || matches!(state.query, ContainingRefsQuery::Running { epoch, .. }
                    if epoch != self.load_epoch))
    }

    pub(crate) fn containing_ref_lists(&self) -> Option<RefLists<'_>> {
        Some((
            self.branches.ready()?,
            self.remote_branches.ready()?,
            self.tags.ready()?,
        ))
    }

    /// Why the refs that contain a commit cannot be listed: the query failed,
    /// or one of the lists it is matched against did.
    pub fn containing_refs_error(&self) -> Option<&str> {
        fn error<T>(list: &Loadable<T>) -> Option<&str> {
            match list {
                Loadable::Error(error) => Some(error),
                _ => None,
            }
        }
        match &self.history_state.containing_refs.query {
            ContainingRefsQuery::Failed(error) => Some(error),
            _ => error(&self.branches)
                .or_else(|| error(&self.remote_branches))
                .or_else(|| error(&self.tags)),
        }
    }
}

#[derive(Debug)]
pub enum ContainingRefsMsg {
    /// Loads what the answer for the selected commit still lacks. `retry` also
    /// loads what failed.
    Ensure {
        repo_id: RepoId,
        commit_id: CommitId,
        retry: bool,
    },
    /// Nothing shows the answer any more.
    Forget { repo_id: RepoId },
    Loaded {
        repo_id: RepoId,
        seq: u64,
        result: Result<Arc<FxHashSet<CommitId>>>,
    },
}

#[derive(Clone, Debug)]
pub struct ContainingRefsEffect {
    pub repo_id: RepoId,
    pub seq: u64,
    pub commit_id: CommitId,
    pub cancellation: CancellationToken,
}

impl ContainingRefsEffect {
    pub fn finished(&self, result: Result<Arc<FxHashSet<CommitId>>>) -> ContainingRefsMsg {
        ContainingRefsMsg::Loaded {
            repo_id: self.repo_id,
            seq: self.seq,
            result,
        }
    }
}
