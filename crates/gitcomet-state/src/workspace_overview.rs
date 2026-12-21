//! The sync state of every repository in a window's workspace, and fetching
//! them all in one batch. See `docs/workspace-overview.md`.

use crate::model::{
    AppState, AutoFetchStatus, Loadable, RepoId, RepoIncomingState, RepoState, RepositoryKey,
};
use crate::msg::{InternalMsg, Msg};
use crate::workspace_sync::{SyncAction, SyncEffect, SyncReply, WorkspaceSync};
use gitcomet_core::domain::{HeadTracking, UpstreamDivergence};
use gitcomet_core::error::Error;
use gitcomet_core::fetch_summary::FetchSummary;
use gitcomet_core::services::CommandOutput;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::SystemTime;

/// Background reads and batch fetches run at most this many at once.
pub const MAX_IN_FLIGHT: usize = 2;

/// How the last fetch of one repository went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FetchOutcome {
    /// A fetch this window ran, with what it changed.
    Fetched(FetchSummary),
    /// An automatic fetch, which reports no counts.
    Succeeded,
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LastFetch {
    pub at: SystemTime,
    pub outcome: FetchOutcome,
}

impl LastFetch {
    pub fn from_result(at: SystemTime, result: &Result<CommandOutput, Error>) -> Self {
        let outcome = match result {
            Ok(output) => FetchOutcome::Fetched(FetchSummary::parse(&output.stdout)),
            Err(error) => FetchOutcome::Failed(short_error(error)),
        };
        Self { at, outcome }
    }

    pub fn failed(&self) -> bool {
        matches!(self.outcome, FetchOutcome::Failed(_))
    }
}

/// The first line of an error, which is what a row's tooltip shows.
pub fn short_error(error: &Error) -> String {
    let text = error.to_string();
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("unknown error")
        .to_owned()
}

/// What a read through a throwaway handle found for a tab without a live
/// repository: one parked by the resource budget or not opened yet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverviewReadout {
    pub tracking: HeadTracking,
    /// HEAD names a branch with no commits.
    pub unborn: bool,
    pub bare: bool,
    pub dirty_files: usize,
    /// The shared Git directory, which deduplicates worktrees in a batch.
    pub common_dir: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OverviewRead {
    pub(crate) request: u64,
    pub(crate) result: Option<Result<OverviewReadout, String>>,
    pub(crate) resolved_dir: Option<PathBuf>,
}

/// Totals of one batch fetch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BatchTotals {
    pub total: usize,
    pub fetched: usize,
    /// Of the fetched, those whose refs changed.
    pub updated: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl BatchTotals {
    pub fn finished(&self) -> usize {
        self.fetched + self.failed + self.skipped
    }

    /// "8 fetched · 3 updated · 1 failed".
    pub fn label(&self) -> String {
        let mut parts = vec![format!("{} fetched", self.fetched)];
        if self.updated > 0 {
            parts.push(format!("{} updated", self.updated));
        }
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", self.skipped));
        }
        parts.join(" · ")
    }
}

/// A batch fetch in progress.
#[derive(Clone, Debug)]
pub struct WorkspaceFetch {
    pub(crate) generation: u64,
    pub(crate) representatives: FxHashMap<RepositoryKey, RepoId>,
    pub(crate) queue: VecDeque<RepoId>,
    pub(crate) in_flight: Vec<RepoId>,
    pub totals: BatchTotals,
    /// Cancel was pressed: nothing more starts, and those running finish.
    pub cancelling: bool,
}

impl WorkspaceFetch {
    pub fn is_fetching(&self, repo_id: RepoId) -> bool {
        self.in_flight.contains(&repo_id)
    }

    pub fn is_queued(&self, repo_id: RepoId) -> bool {
        self.queue.contains(&repo_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceOverviewState {
    /// The panel is showing, so rows are kept fresh.
    pub open: bool,
    pub(crate) reads: FxHashMap<RepoId, OverviewRead>,
    pub(crate) read_queue: VecDeque<RepoId>,
    pub(crate) reads_in_flight: Vec<RepoId>,
    pub fetch: Option<WorkspaceFetch>,
    pub sync: Option<std::sync::Arc<WorkspaceSync>>,
    pub last_batch: Option<BatchTotals>,
    pub(crate) next_request: u64,
    /// Bumped on every change the panel shows.
    pub rev: u64,
}

impl WorkspaceOverviewState {
    pub(crate) fn next_request(&mut self) -> u64 {
        self.next_request = self.next_request.wrapping_add(1);
        self.next_request
    }

    pub(crate) fn readout(&self, repo_id: RepoId) -> Option<&Result<OverviewReadout, String>> {
        self.reads.get(&repo_id)?.result.as_ref()
    }

    pub(crate) fn common_dir<'a>(&'a self, repo: &'a RepoState) -> Option<&'a std::path::Path> {
        repo.common_dir.as_deref().or_else(|| {
            let read = self.reads.get(&repo.id)?;
            read.resolved_dir
                .as_deref()
                .or_else(|| Some(read.result.as_ref()?.as_ref().ok()?.common_dir.as_path()))
        })
    }

    pub(crate) fn fetch_key(&self, repo: &RepoState) -> RepositoryKey {
        self.common_dir(repo)
            .map(|path| RepositoryKey::CommonDir(path.to_owned()))
            .unwrap_or_else(|| repo.repository_key())
    }

    pub fn is_reading(&self, repo_id: RepoId) -> bool {
        self.reads_in_flight.contains(&repo_id) || self.read_queue.contains(&repo_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_readout_for_test(
        &mut self,
        repo_id: RepoId,
        result: Result<OverviewReadout, String>,
    ) {
        self.reads.insert(
            repo_id,
            OverviewRead {
                request: 0,
                result: Some(result),
                resolved_dir: None,
            },
        );
    }
}

/// What a row shows instead of, or next to, its counts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowState {
    /// Tracking an upstream; the counts apply.
    Tracking,
    Detached,
    NoCommits,
    NoUpstream,
    FetchFailed(String),
    CannotRead(String),
    /// Nothing is known yet.
    Reading,
}

impl RowState {
    pub fn label(&self) -> Option<&'static str> {
        match self {
            Self::Tracking => None,
            Self::Detached => Some("detached"),
            Self::NoCommits => Some("no commits"),
            Self::NoUpstream => Some("no upstream"),
            Self::FetchFailed(_) => Some("fetch failed"),
            Self::CannotRead(_) => Some("cannot read"),
            Self::Reading => Some("reading"),
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::FetchFailed(reason) | Self::CannotRead(reason) => Some(reason),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverviewRow {
    pub repo_id: RepoId,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub state: RowState,
    pub divergence: Option<UpstreamDivergence>,
    /// `None` for a bare repository, or before the count is known.
    pub dirty_files: Option<usize>,
    pub last_fetch: Option<LastFetch>,
    /// The tab has a live repository; otherwise it is parked or not opened.
    pub live: bool,
    pub fetching: bool,
    pub queued: bool,
}

impl OverviewRow {
    pub fn behind(&self) -> usize {
        self.divergence.map_or(0, |divergence| divergence.behind)
    }

    pub fn ahead(&self) -> usize {
        self.divergence.map_or(0, |divergence| divergence.ahead)
    }

    pub fn modified(&self) -> bool {
        self.dirty_files.is_some_and(|files| files > 0)
    }

    /// Lower is more urgent: failed, then behind, then ahead, then modified.
    pub fn attention(&self) -> u8 {
        match self.state {
            RowState::FetchFailed(_) | RowState::CannotRead(_) => 0,
            _ if self.behind() > 0 => 1,
            _ if self.ahead() > 0 => 2,
            _ if self.modified() => 3,
            _ => 4,
        }
    }

    /// Behind or ahead, so a pull or a push is due.
    pub fn to_sync(&self) -> bool {
        self.behind() > 0 || self.ahead() > 0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OverviewSort {
    #[default]
    TabOrder,
    NeedsAttention,
}

/// The rows of every tab, in tab order or by attention.
pub fn rows(state: &AppState, sort: OverviewSort) -> Vec<OverviewRow> {
    let overview = &state.workspace_overview;
    let mut rows: Vec<_> = state
        .repo_tab_order()
        .into_iter()
        .filter_map(|repo_id| state.repos.iter().find(|repo| repo.id == repo_id))
        .map(|repo| row(repo, overview))
        .collect();
    if sort == OverviewSort::NeedsAttention {
        rows.sort_by_key(OverviewRow::attention);
    }
    rows
}

/// Whether a tab has a live repository to read from and fetch with.
pub fn is_live(repo: &RepoState) -> bool {
    !repo.is_backend_parked() && matches!(repo.open, Loadable::Ready(()))
}

fn row(repo: &RepoState, overview: &WorkspaceOverviewState) -> OverviewRow {
    let live = is_live(repo);
    let readout = (!live).then(|| overview.readout(repo.id)).flatten();
    let tracking = match (&repo.incoming, readout) {
        (_, Some(Ok(readout))) => Some(readout.tracking.clone()),
        (RepoIncomingState::Current(snapshot) | RepoIncomingState::Stale(snapshot), _) => {
            Some(snapshot.tracking.clone())
        }
        (RepoIncomingState::Unknown, _) => None,
    };
    let last_fetch = last_fetch(repo);
    let (unborn, dirty_files) = match readout {
        Some(Ok(readout)) => (
            readout.unborn,
            (!readout.bare).then_some(readout.dirty_files),
        ),
        _ if live => (live_unborn(repo), live_dirty_files(repo)),
        _ => (false, None),
    };
    let open_error = match &repo.open {
        Loadable::Error(error) => Some(error.clone()),
        _ => None,
    };
    let state = if let Some(error) = open_error.or_else(|| match readout {
        Some(Err(error)) => Some(error.clone()),
        _ => None,
    }) {
        RowState::CannotRead(error)
    } else if let Some(LastFetch {
        outcome: FetchOutcome::Failed(error),
        ..
    }) = &last_fetch
    {
        RowState::FetchFailed(error.clone())
    } else if unborn {
        RowState::NoCommits
    } else {
        match &tracking {
            None => RowState::Reading,
            Some(HeadTracking::Detached) => RowState::Detached,
            Some(HeadTracking::Untracked { .. }) => RowState::NoUpstream,
            Some(HeadTracking::Tracking { .. }) => RowState::Tracking,
        }
    };
    let branch = match &tracking {
        Some(HeadTracking::Untracked { branch } | HeadTracking::Tracking { branch, .. }) => {
            Some(branch.clone())
        }
        _ => match &repo.head_branch {
            Loadable::Ready(branch)
                if live && !matches!(tracking, Some(HeadTracking::Detached)) =>
            {
                Some(branch.clone())
            }
            _ => None,
        },
    };
    let fetch = overview.fetch.as_ref();
    let representative = fetch
        .and_then(|batch| batch.representatives.get(&overview.fetch_key(repo)))
        .copied()
        .unwrap_or(repo.id);
    OverviewRow {
        repo_id: repo.id,
        path: repo.spec.workdir.clone(),
        branch,
        state,
        divergence: tracking.as_ref().and_then(HeadTracking::divergence),
        dirty_files,
        last_fetch,
        live,
        fetching: fetch.is_some_and(|fetch| fetch.is_fetching(representative)),
        queued: fetch.is_some_and(|fetch| fetch.is_queued(representative)),
    }
}

/// The newer of this window's own last fetch and the automatic fetch's.
fn last_fetch(repo: &RepoState) -> Option<LastFetch> {
    let automatic = match &repo.auto_fetch.status {
        AutoFetchStatus::Failed { at, error } => Some(LastFetch {
            at: *at,
            outcome: FetchOutcome::Failed(short_error(error)),
        }),
        _ => repo.auto_fetch.last_success_at.map(|at| LastFetch {
            at,
            outcome: FetchOutcome::Succeeded,
        }),
    };
    match (repo.last_fetch.clone(), automatic) {
        (Some(own), Some(automatic)) if automatic.at > own.at => Some(automatic),
        (Some(own), _) => Some(own),
        (None, automatic) => automatic,
    }
}

fn live_unborn(repo: &RepoState) -> bool {
    matches!(repo.head_branch, Loadable::Ready(_))
        && matches!(repo.branches, Loadable::Ready(_))
        && repo.detached_head_commit.is_none()
        && repo.head_commit_id().is_none()
        && !repo.is_bare()
}

fn live_dirty_files(repo: &RepoState) -> Option<usize> {
    if repo.is_bare() {
        return None;
    }
    let Loadable::Ready(status) = &repo.status else {
        return None;
    };
    Some(distinct_paths(&status.staged, &status.unstaged))
}

/// Files with staged or unstaged changes, each counted once.
pub fn distinct_paths(
    staged: &[gitcomet_core::domain::FileStatus],
    unstaged: &[gitcomet_core::domain::FileStatus],
) -> usize {
    if staged.is_empty() || unstaged.is_empty() {
        return staged.len() + unstaged.len();
    }
    let staged_paths: FxHashSet<_> = staged.iter().map(|file| &file.path).collect();
    staged.len()
        + unstaged
            .iter()
            .filter(|file| !staged_paths.contains(&file.path))
            .count()
}

/// For the Home badge: how many repositories are behind or ahead, and how many
/// have uncommitted files.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SyncBadge {
    pub to_sync: usize,
    pub modified: usize,
}

impl SyncBadge {
    pub fn for_rows(rows: &[OverviewRow]) -> Self {
        Self {
            to_sync: rows.iter().filter(|row| row.to_sync()).count(),
            modified: rows.iter().filter(|row| row.modified()).count(),
        }
    }

    /// "2 to sync · 1 modified", or `None` when there is nothing to say.
    pub fn label(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.to_sync > 0 {
            parts.push(format!("{} to sync", self.to_sync));
        }
        if self.modified > 0 {
            parts.push(format!("{} modified", self.modified));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// The badge for a whole window without building its rows: the file lists
/// of a large status are only checked for being non-empty.
pub fn sync_badge(state: &AppState) -> SyncBadge {
    let overview = &state.workspace_overview;
    let mut badge = SyncBadge::default();
    for repo in &state.repos {
        let readout = match overview.readout(repo.id) {
            Some(Ok(readout)) if !is_live(repo) => Some(readout),
            _ => None,
        };
        let divergence = match (readout, &repo.incoming) {
            (Some(readout), _) => readout.tracking.divergence(),
            (None, RepoIncomingState::Current(snapshot) | RepoIncomingState::Stale(snapshot)) => {
                snapshot.tracking.divergence()
            }
            (None, RepoIncomingState::Unknown) => None,
        };
        if divergence.is_some_and(|divergence| divergence.ahead + divergence.behind > 0) {
            badge.to_sync += 1;
        }
        let modified = match readout {
            Some(readout) => readout.dirty_files > 0,
            None if is_live(repo) && !repo.is_bare() => matches!(
                &repo.status,
                Loadable::Ready(status) if !status.staged.is_empty() || !status.unstaged.is_empty()
            ),
            None => false,
        };
        if modified {
            badge.modified += 1;
        }
    }
    badge
}

#[derive(Clone, Debug)]
pub enum WorkspaceOverviewMsg {
    Sync(SyncAction),
    /// The panel opened: refresh every row.
    Open,
    Close,
    /// Fetch every repository, worktrees sharing a Git directory once.
    FetchAll,
    /// Fetch one repository, joining a running batch.
    Fetch {
        repo_id: RepoId,
    },
    /// Skip the repositories not yet started.
    CancelFetch,
}

impl WorkspaceOverviewMsg {
    pub fn runs_git(&self) -> bool {
        matches!(
            self,
            Self::FetchAll
                | Self::Fetch { .. }
                | Self::Sync(SyncAction::Preview | SyncAction::Apply { .. })
        )
    }
}

#[derive(Clone, Debug)]
pub enum WorkspaceOverviewEffect {
    Sync(SyncEffect),
    /// Reads tracking and uncommitted files through a throwaway handle.
    Read {
        repo_id: RepoId,
        workdir: PathBuf,
        request: u64,
    },
    /// Fetches through a throwaway handle, without prompting.
    Fetch {
        repo_id: RepoId,
        workdir: PathBuf,
        prune: bool,
        generation: u64,
    },
}

impl WorkspaceOverviewEffect {
    pub(crate) fn failed(self, error: Error) -> Msg {
        let reply = match self {
            Self::Sync(effect) => WorkspaceOverviewReply::Sync(effect.failed(error)),
            Self::Read {
                repo_id, request, ..
            } => WorkspaceOverviewReply::Read {
                repo_id,
                request,
                result: Err(error),
            },
            Self::Fetch {
                repo_id,
                generation,
                ..
            } => WorkspaceOverviewReply::Fetched {
                repo_id,
                generation,
                result: Err(error),
            },
        };
        Msg::Internal(InternalMsg::WorkspaceOverview(reply))
    }
}

#[derive(Clone, Debug)]
pub enum WorkspaceOverviewReply {
    Sync(SyncReply),
    Read {
        repo_id: RepoId,
        request: u64,
        result: Result<OverviewReadout, Error>,
    },
    Fetched {
        repo_id: RepoId,
        generation: u64,
        result: Result<CommandOutput, Error>,
    },
}
