//! Commit search across many repositories at once: one `git log` per
//! repository, merged newest first. The search belongs to the window, not to
//! one repository, so its state lives on [`crate::model::AppState`].

use crate::model::RepoId;
use gitcomet_base::Loadable;
use gitcomet_core::commit_search::{
    CommitSearchFile, CommitSearchHit, CommitSearchPage, CommitSearchQuery, MAX_TOTAL_HITS,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::CancellationToken;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Thread-name prefix of the search workers, derived once from the product
/// identity.
pub static REPO_SEARCH_THREAD: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "{}-repo-search",
        gitcomet_core::identity::current().executable_name()
    )
});
/// How many repositories are searched at once.
pub const REPO_SEARCH_WORKERS: usize = 3;
/// How long one repository may search before it is reported as failed.
pub const REPO_SEARCH_TIMEOUT: Duration = Duration::from_secs(60);

/// Where one repository's search stands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RepoSearchStatus {
    Searching,
    Done {
        /// The repository had more matches than it returned.
        more: bool,
    },
    /// Shares its Git directory with a repository listed before it, such as
    /// a linked worktree, so its commits are already in the results.
    Duplicate,
    /// Stopped before it finished.
    Cancelled,
    Failed(String),
}

/// One repository the search covers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoSearchTarget {
    /// Its working folder, as the scope listed it.
    pub path: PathBuf,
    pub status: RepoSearchStatus,
    /// Its Git directory, known once it has been searched.
    pub common_dir: Option<PathBuf>,
    pub hits: Arc<Vec<CommitSearchHit>>,
}

impl RepoSearchTarget {
    pub(crate) fn searching(path: PathBuf) -> Self {
        Self {
            path,
            status: RepoSearchStatus::Searching,
            common_dir: None,
            hits: Arc::default(),
        }
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.status, RepoSearchStatus::Failed(_))
    }
}

/// One merged result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoSearchHit {
    /// The working folder of the repository it came from.
    pub repo: PathBuf,
    pub hit: CommitSearchHit,
}

/// The selected hit's changed files and one file's patch.
#[derive(Clone, Debug)]
pub struct RepoSearchPreview {
    pub repo: Option<PathBuf>,
    pub commit: Option<CommitId>,
    pub files: Loadable<Arc<Vec<CommitSearchFile>>>,
    pub path: Option<String>,
    pub patch: Loadable<Arc<str>>,
    pub(crate) request: u64,
    pub(crate) cancellation: CancellationToken,
}

impl Default for RepoSearchPreview {
    fn default() -> Self {
        Self {
            repo: None,
            commit: None,
            files: Loadable::NotLoaded,
            path: None,
            patch: Loadable::NotLoaded,
            request: 0,
            cancellation: CancellationToken::default(),
        }
    }
}

impl RepoSearchPreview {
    /// Whether this preview shows `commit` of `repo`.
    pub fn is_for(&self, repo: &std::path::Path, commit: &CommitId) -> bool {
        self.repo.as_deref() == Some(repo) && self.commit.as_ref() == Some(commit)
    }
}

#[derive(Clone, Debug, Default)]
pub struct RepoSearchState {
    pub query: Option<CommitSearchQuery>,
    pub targets: Vec<RepoSearchTarget>,
    /// Every repository's hits, newest first, at most [`MAX_TOTAL_HITS`].
    pub hits: Arc<Vec<RepoSearchHit>>,
    /// Hits were left out: a repository had more, or the total was cut.
    pub limited: bool,
    pub preview: RepoSearchPreview,
    /// Advances on every change the panel draws.
    pub rev: u64,
    pub(crate) request: u64,
    pub(crate) cancellation: CancellationToken,
}

impl RepoSearchState {
    pub fn is_searching(&self) -> bool {
        self.targets
            .iter()
            .any(|target| target.status == RepoSearchStatus::Searching)
    }

    /// Repositories with at least one hit.
    pub fn matching_repositories(&self) -> usize {
        self.targets
            .iter()
            .filter(|target| {
                target.status != RepoSearchStatus::Duplicate && !target.hits.is_empty()
            })
            .count()
    }

    pub fn failed_targets(&self) -> impl Iterator<Item = &RepoSearchTarget> {
        self.targets.iter().filter(|target| target.is_failed())
    }

    /// Identifies the running search; completions for another are stale.
    pub fn request(&self) -> u64 {
        self.request
    }

    pub(crate) fn bump(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// Rebuilds the merged list from every target's hits.
    pub(crate) fn merge(&mut self) {
        let mut hits: Vec<RepoSearchHit> = self
            .targets
            .iter()
            .filter(|target| target.status != RepoSearchStatus::Duplicate)
            .flat_map(|target| {
                target.hits.iter().map(|hit| RepoSearchHit {
                    repo: target.path.clone(),
                    hit: hit.clone(),
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.hit
                .time
                .cmp(&a.hit.time)
                .then_with(|| a.hit.id.0.cmp(&b.hit.id.0))
                .then_with(|| a.repo.cmp(&b.repo))
        });
        let cut = hits.len() > MAX_TOTAL_HITS;
        hits.truncate(MAX_TOTAL_HITS);
        self.limited = cut
            || self
                .targets
                .iter()
                .any(|target| matches!(target.status, RepoSearchStatus::Done { more: true }));
        self.hits = Arc::new(hits);
    }
}

/// What one repository's search returned.
#[derive(Clone, Debug)]
pub struct RepoSearchOutcome {
    pub page: CommitSearchPage,
    pub common_dir: Option<PathBuf>,
}

/// What a preview read returned.
#[derive(Clone, Debug)]
pub enum RepoSearchPreviewData {
    Files(Vec<CommitSearchFile>),
    Patch { path: String, text: String },
}

#[derive(Debug)]
pub enum RepoSearchMsg {
    /// Search `targets`, working folders, cancelling any earlier search.
    Start {
        query: CommitSearchQuery,
        targets: Vec<PathBuf>,
    },
    /// Stop searching; results so far stay.
    Cancel,
    /// Search the failed repositories again with the same query.
    Retry,
    /// Stop and forget the search.
    Clear,
    /// Show `commit`'s files, and with `path` that file's patch.
    Preview {
        repo: PathBuf,
        commit: CommitId,
        path: Option<String>,
    },
}

/// Work for the search workers.
#[derive(Clone, Debug)]
pub enum RepoSearchEffect {
    Search {
        request: u64,
        target: PathBuf,
        /// The open tab on this folder, whose handle is reused.
        open_repo: Option<RepoId>,
        query: CommitSearchQuery,
        cancellation: CancellationToken,
    },
    Preview {
        request: u64,
        repo: PathBuf,
        open_repo: Option<RepoId>,
        commit: CommitId,
        path: Option<String>,
        cancellation: CancellationToken,
    },
}

/// The reply a search worker would have sent, for work that never ran.
pub(crate) fn unavailable(
    work: RepoSearchEffect,
    error: gitcomet_core::error::Error,
) -> crate::msg::Msg {
    use crate::msg::{InternalMsg, Msg};
    match work {
        RepoSearchEffect::Search {
            request, target, ..
        } => Msg::Internal(InternalMsg::RepoSearchFinished {
            request,
            target,
            result: Err(error),
        }),
        RepoSearchEffect::Preview { request, path, .. } => {
            Msg::Internal(InternalMsg::RepoSearchPreviewLoaded {
                request,
                path,
                result: Err(error),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, time: i64) -> CommitSearchHit {
        CommitSearchHit {
            id: CommitId(id.into()),
            time,
            author: String::new(),
            summary: id.into(),
            message: id.into(),
        }
    }

    fn done(path: &str, hits: Vec<CommitSearchHit>, more: bool) -> RepoSearchTarget {
        RepoSearchTarget {
            path: PathBuf::from(path),
            status: RepoSearchStatus::Done { more },
            common_dir: None,
            hits: Arc::new(hits),
        }
    }

    #[test]
    fn merging_sorts_newest_first_then_by_hash() {
        let mut state = RepoSearchState {
            targets: vec![
                done("/a", vec![hit("b2", 10), hit("a1", 5)], false),
                done("/b", vec![hit("a0", 10)], false),
            ],
            ..RepoSearchState::default()
        };
        state.merge();
        let order: Vec<_> = state
            .hits
            .iter()
            .map(|hit| hit.hit.summary.as_str())
            .collect();
        assert_eq!(order, ["a0", "b2", "a1"]);
        assert!(!state.limited);
        assert_eq!(state.matching_repositories(), 2);
    }

    #[test]
    fn merging_marks_cut_results_and_skips_duplicates() {
        let many = (0..MAX_TOTAL_HITS as i64 + 1)
            .map(|n| hit(&format!("{n:x}"), n))
            .collect();
        let mut duplicate = done("/c", vec![hit("dd", 99_999)], false);
        duplicate.status = RepoSearchStatus::Duplicate;
        let mut state = RepoSearchState {
            targets: vec![done("/a", many, false), duplicate],
            ..RepoSearchState::default()
        };
        state.merge();
        assert_eq!(state.hits.len(), MAX_TOTAL_HITS);
        assert!(state.limited);
        assert!(
            state
                .hits
                .iter()
                .all(|hit| hit.repo == std::path::Path::new("/a"))
        );
        assert_eq!(state.matching_repositories(), 1);

        let mut state = RepoSearchState {
            targets: vec![done("/a", vec![hit("aa", 1)], true)],
            ..RepoSearchState::default()
        };
        state.merge();
        assert!(state.limited);
    }
}
