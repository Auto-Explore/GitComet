//! Which local branches can go, and deleting the ones the user chose.

use crate::domain::{Branch, CommitId, Remote, SubmoduleStatus};
use crate::error::{Error, ErrorKind, WorktreeRemovalBlocker};
use crate::git_flow::config::FlowProblem;
use crate::git_flow::facts::{open_sibling, read_branch_worktree};
use crate::git_flow::snapshot::GitFlowSnapshot;
use crate::git_operation::{self, GitOperationContext, GitOperationEvent};
use crate::git_progress::GitProgressMeter;
use crate::services::{CancellationToken, GitRepository, Result};
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A branch whose last commit is older counts as inactive: six months.
pub const INACTIVE_AFTER: Duration = Duration::from_secs(183 * 24 * 60 * 60);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum CleanupReason {
    /// It tracked a branch that its remote no longer has.
    RemoteDeleted,
    UpstreamMissing,
    /// The named branch, which the clean-up never offers, contains it.
    MergedInto(String),
    Inactive,
}

/// Commits that are on none of the refs the clean-up leaves alone.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LostCommits {
    Counted(usize),
    UnverifiedReflog,
    Unknown,
}

impl LostCommits {
    pub fn is_none(self) -> bool {
        self == Self::Counted(0)
    }
}

/// Why a worktree is not removed, and its branch stays with it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CleanupBlocker {
    Removal(WorktreeRemovalBlocker),
    Locked,
    /// A rebase, bisect or other Git operation is using the branch.
    Operation,
    /// More than one worktree has the branch checked out.
    SeveralWorktrees,
    /// Its folder is gone, such as one on a drive that is not connected.
    Missing,
    ExtraFiles,
    Filter,
    PrivateData,
    Overlap,
    Unreadable,
}

impl CleanupBlocker {
    /// Completes "its worktree …".
    pub fn reason(self) -> &'static str {
        match self {
            Self::Removal(WorktreeRemovalBlocker::Changes) => "has changes or untracked files",
            Self::Removal(WorktreeRemovalBlocker::Submodules) => "has loaded submodules",
            Self::Locked => "is locked",
            Self::Operation => "has a Git operation in progress",
            Self::SeveralWorktrees => "is not the only one with this branch",
            Self::Missing => "is missing",
            Self::ExtraFiles => "contains ignored or untracked files",
            Self::Filter => "uses a Git filter that may run during removal",
            Self::PrivateData => "has private files, refs or recovery history",
            Self::Overlap => "overlaps another worktree",
            Self::Unreadable => "could not be verified",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanupWorktree {
    pub path: PathBuf,
    pub blocked: Option<CleanupBlocker>,
}

/// A branch the clean-up offers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanupBranch {
    pub name: String,
    pub tip: CommitId,
    /// The tip's committer date in Unix seconds.
    pub committed_at: Option<i64>,
    pub reason: CleanupReason,
    pub lost_commits: LostCommits,
    /// The linked worktree that has it checked out.
    pub worktree: Option<CleanupWorktree>,
}

impl CleanupBranch {
    fn branch_refusal(&self) -> Option<&'static str> {
        if self.reason == CleanupReason::UpstreamMissing {
            return Some("its upstream deletion was not verified");
        }
        if self.lost_commits == LostCommits::UnverifiedReflog {
            return Some("its previous tips are not known to be safe");
        }
        (!self.lost_commits.is_none()).then_some("its commits are not known to be safe")
    }

    pub fn can_delete(&self) -> bool {
        self.branch_refusal().is_none() && self.blocked().is_none()
    }

    pub fn blocked(&self) -> Option<CleanupBlocker> {
        self.worktree.as_ref()?.blocked
    }

    pub fn target(&self) -> BranchCleanupTarget {
        BranchCleanupTarget {
            name: self.name.clone(),
            tip: self.tip.clone(),
            reason: self.reason.clone(),
            lost_commits: self.lost_commits,
            worktree: self.worktree.as_ref().map(|worktree| worktree.path.clone()),
        }
    }
}

/// A chosen branch as the user saw it; it is deleted only while this holds.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BranchCleanupTarget {
    pub name: String,
    pub tip: CommitId,
    pub reason: CleanupReason,
    pub lost_commits: LostCommits,
    /// Removed before the branch is deleted.
    pub worktree: Option<PathBuf>,
}

/// The branches the user chose from a list.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BranchCleanupChoice {
    /// When the list was read, so that the same branches count as inactive.
    pub listed_at: SystemTime,
    pub targets: Vec<BranchCleanupTarget>,
}

/// What became of one target.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BranchCleanupOutcome {
    pub name: String,
    pub tip: CommitId,
    pub removed_worktree: Option<PathBuf>,
    pub result: BranchCleanupResult,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum BranchCleanupResult {
    Deleted,
    /// Deleted, but its settings stayed, for this reason.
    SettingsLeft(String),
    /// The branch stayed, for this reason.
    Kept(String),
}

impl BranchCleanupOutcome {
    pub fn deleted(&self) -> bool {
        !matches!(self.result, BranchCleanupResult::Kept(_))
    }

    /// What did not go as asked.
    pub fn problem(&self) -> Option<String> {
        let name = &self.name;
        match (&self.result, &self.removed_worktree) {
            (BranchCleanupResult::Deleted, _) => None,
            (BranchCleanupResult::SettingsLeft(reason), _) => {
                Some(format!("{name} is deleted, but not its settings: {reason}"))
            }
            (BranchCleanupResult::Kept(reason), Some(_)) => {
                Some(format!("Kept {name} without its worktree: {reason}"))
            }
            (BranchCleanupResult::Kept(reason), None) => Some(format!("Kept {name}: {reason}")),
        }
    }
}

/// What a backend needs to find the branches that can go.
pub struct CleanupRequest {
    pub branches: Vec<Branch>,
    /// Local branches that never go, in the order **Merged into** prefers.
    pub kept: Vec<String>,
    /// Unix seconds; a branch last committed to before is inactive.
    pub inactive_before: i64,
}

/// The branches that can go, by name.
pub fn list_cleanup_branches(
    repo: &dyn GitRepository,
    now: SystemTime,
    cancellation: &CancellationToken,
) -> Result<Vec<CleanupBranch>> {
    let mut branches = candidates(repo, now, cancellation)?;
    for branch in &mut branches {
        cancellation.check_cancelled()?;
        if let Some(worktree) = &mut branch.worktree
            && worktree.blocked.is_none()
        {
            worktree.blocked = worktree_blocker(repo, &branch.name, &worktree.path, cancellation)?;
            if worktree.blocked.is_none() {
                worktree.blocked = match repo.check_cleanup_worktree(
                    &branch.name,
                    &branch.tip,
                    &worktree.path,
                    cancellation,
                ) {
                    Ok(blocker) => blocker,
                    Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => {
                        return Err(error);
                    }
                    Err(_) => Some(CleanupBlocker::Unreadable),
                };
            }
        }
    }
    Ok(branches)
}

fn candidates(
    repo: &dyn GitRepository,
    now: SystemTime,
    cancellation: &CancellationToken,
) -> Result<Vec<CleanupBranch>> {
    let inactive_before = now
        .checked_sub(INACTIVE_AFTER)
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |age| i64::try_from(age.as_secs()).unwrap_or(i64::MAX));
    let branches = repo.list_branches(cancellation)?;
    let request = CleanupRequest {
        kept: kept_branches(repo, &branches, cancellation)?,
        branches,
        inactive_before,
    };
    repo.cleanup_candidates(&request, cancellation)
}

fn kept_branches(
    repo: &dyn GitRepository,
    branches: &[Branch],
    cancellation: &CancellationToken,
) -> Result<Vec<String>> {
    let remotes = repo.list_remotes(cancellation)?;
    if let Some(remote) = remotes
        .iter()
        .find(|remote| remote.default_branch.is_none())
    {
        return Err(refusal(format!(
            "Cannot verify the default branch of {}. Fetch it and run git remote set-head <remote> --auto before cleanup.",
            remote.name
        )));
    }
    let is_default = |remote: &Remote, name: &str| remote.default_branch.as_deref() == Some(name);
    let defaults = branches
        .iter()
        .filter(|branch| {
            remotes
                .iter()
                .any(|remote| is_default(remote, &branch.name))
                || branch.configured_upstream().is_some_and(|upstream| {
                    remotes.iter().any(|remote| {
                        remote.name == upstream.remote && is_default(remote, &upstream.branch)
                    })
                })
        })
        .map(|branch| branch.name.clone());
    let current = repo.current_branch(cancellation)?;
    let main_worktree = repo.list_worktrees(cancellation)?.into_iter().next();
    let flow = GitFlowSnapshot::from_inputs(&repo.git_flow_inputs(cancellation)?);
    if flow.paused.is_some() {
        return Err(refusal(
            "Finish the paused Git Flow operation before cleanup.".into(),
        ));
    }
    if flow.problems.iter().any(|problem| {
        matches!(
            problem,
            FlowProblem::SharedFileUnreadable { .. } | FlowProblem::StateFileUnreadable { .. }
        )
    }) {
        return Err(refusal(
            "Cannot verify the Git Flow settings or operation state.".into(),
        ));
    }
    let bases = flow
        .config
        .into_iter()
        .chain(flow.shared.and_then(|shared| shared.config))
        .flat_map(|config| config.bases)
        .map(|base| base.name)
        .chain(flow.branch_bases.into_values());

    let mut available: FxHashSet<_> = branches.iter().map(|branch| branch.name.as_str()).collect();
    let mut kept = Vec::new();
    for name in defaults
        .chain([current])
        .chain(main_worktree.and_then(|worktree| worktree.branch))
        .chain(bases)
    {
        if available.remove(name.as_str()) {
            kept.push(name);
        }
    }
    Ok(kept)
}

/// Why the worktree at `path` cannot be removed with `branch` right now.
fn worktree_blocker(
    repo: &dyn GitRepository,
    branch: &str,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<Option<CleanupBlocker>> {
    let read = || -> Result<Option<CleanupBlocker>> {
        let worktree = read_branch_worktree(repo, branch, path.to_owned(), true, cancellation)?;
        if worktree.state.operation.is_some() {
            return Ok(Some(CleanupBlocker::Operation));
        }
        if !worktree.state.clean || worktree.untracked {
            return Ok(Some(CleanupBlocker::Removal(
                WorktreeRemovalBlocker::Changes,
            )));
        }
        let submodules = open_sibling(repo, path)?.list_submodules(cancellation)?;
        let loaded = submodules
            .iter()
            .any(|submodule| submodule.status != SubmoduleStatus::NotInitialized);
        Ok(loaded.then_some(CleanupBlocker::Removal(WorktreeRemovalBlocker::Submodules)))
    };
    match read() {
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => Err(error),
        // A Git Flow command is paused there.
        Err(error) if matches!(error.kind(), ErrorKind::GitFlow(_)) => {
            Ok(Some(CleanupBlocker::Operation))
        }
        Err(_) => Ok(Some(CleanupBlocker::Unreadable)),
        blocker => blocker,
    }
}

/// Deletes the chosen branches that still are as the user saw them, one
/// outcome for each. Fails only before it changed anything.
pub fn clean_up_branches(
    repo: &dyn GitRepository,
    choice: &BranchCleanupChoice,
    cancellation: &CancellationToken,
) -> Result<Vec<BranchCleanupOutcome>> {
    let operation = git_operation::current();
    // What the commands list to decide says nothing to the user.
    let silent = operation.as_ref().map(GitOperationContext::silent);
    let _scope = silent.as_ref().map(git_operation::attach);
    cancellation.check_cancelled()?;
    if choice.targets.is_empty() {
        return Ok(Vec::new());
    }
    let rows = candidates(repo, choice.listed_at, cancellation);
    let excluded = rows
        .as_ref()
        .into_iter()
        .flatten()
        .map(|row| row.name.as_str())
        .chain(choice.targets.iter().map(|target| target.name.as_str()))
        .collect();
    Ok(choice
        .targets
        .iter()
        .enumerate()
        .map(|(done, target)| {
            if let Some(operation) = &operation
                && !cancellation.is_cancelled()
            {
                operation.emit(GitOperationEvent::Progress(GitProgressMeter::estimated(
                    format!("Deleting {}", target.name),
                    (done * 100 / choice.targets.len()) as u8,
                )));
            }
            let selection = CleanupSelection {
                target,
                listed_at: choice.listed_at,
                excluded: &excluded,
            };
            clean_up(repo, &selection, rows.as_deref(), cancellation)
        })
        .collect())
}

fn clean_up(
    repo: &dyn GitRepository,
    selection: &CleanupSelection<'_>,
    rows: std::result::Result<&[CleanupBranch], &Error>,
    cancellation: &CancellationToken,
) -> BranchCleanupOutcome {
    let target = selection.target;
    let mut removed_worktree = None;
    let deleted = (|| {
        cancellation.check_cancelled()?;
        checked_row(rows.map_err(Clone::clone)?, target)?;
        let finishing = GitOperationContext::new("Clean up branches", |_, _| {});
        let _scope = git_operation::attach(&finishing);
        if let Some(path) = &target.worktree {
            repo.remove_cleanup_worktree(selection)?;
            removed_worktree = Some(path.clone());
        }
        repo.delete_cleanup_branch(selection)
    })();
    let reason = |error: Error| match error.kind() {
        ErrorKind::Cancelled => "cancelled".to_string(),
        _ => error.to_string(),
    };
    let result = match deleted {
        Err(error) => BranchCleanupResult::Kept(reason(error)),
        Ok(Ok(())) => BranchCleanupResult::Deleted,
        Ok(Err(error)) => BranchCleanupResult::SettingsLeft(reason(error)),
    };
    BranchCleanupOutcome {
        name: target.name.clone(),
        tip: target.tip.clone(),
        removed_worktree,
        result,
    }
}

fn changed_selection() -> Error {
    refusal("it changed since the list was read".into())
}

fn checked_row<'a>(
    rows: &'a [CleanupBranch],
    target: &BranchCleanupTarget,
) -> Result<&'a CleanupBranch> {
    let row = rows
        .iter()
        .find(|row| row.name == target.name)
        .ok_or_else(changed_selection)?;
    if row.tip != target.tip
        || row.reason != target.reason
        || row.lost_commits != target.lost_commits
    {
        return Err(changed_selection());
    }
    if let Some(reason) = row.branch_refusal() {
        return Err(refusal(reason.into()));
    }
    Ok(row)
}

pub struct CleanupSelection<'a> {
    pub(crate) target: &'a BranchCleanupTarget,
    pub(crate) listed_at: SystemTime,
    pub(crate) excluded: &'a FxHashSet<&'a str>,
}

impl CleanupSelection<'_> {
    pub fn target(&self) -> &BranchCleanupTarget {
        self.target
    }

    pub fn excludes(&self, branch: &str) -> bool {
        self.excluded.contains(branch)
    }

    pub fn verify_while_locked(
        &self,
        repo: &dyn GitRepository,
        keeper: &str,
        expected_worktree: Option<&Path>,
    ) -> Result<()> {
        let target = self.target;
        let cancellation = CancellationToken::new();
        let rows = candidates(repo, self.listed_at, &cancellation)?;
        if let Some(name) = keeper.strip_prefix("refs/heads/")
            && (self.excludes(name) || rows.iter().any(|row| row.name == name))
        {
            return Err(changed_selection());
        }
        let row = checked_row(&rows, target)?;
        match (
            repo.branch_worktree(&target.name)?.as_deref(),
            expected_worktree,
        ) {
            (now, shown) if now == shown => {}
            (None, Some(path)) => {
                return Err(refusal(format!(
                    "its worktree at {} no longer has it checked out",
                    path.display()
                )));
            }
            _ => return Err(refusal("another worktree has it checked out now".into())),
        }
        if row.worktree.as_ref().map(|tree| tree.path.as_path()) != expected_worktree {
            return Err(changed_selection());
        }
        if let Some(path) = expected_worktree {
            let blocked = match row.blocked() {
                Some(blocked) => Some(blocked),
                None => worktree_blocker(repo, &target.name, path, &cancellation)?,
            };
            if let Some(blocker) = blocked {
                return Err(refusal(format!(
                    "its worktree at {} {}",
                    path.display(),
                    blocker.reason()
                )));
            }
        }
        Ok(())
    }
}

fn refusal(reason: String) -> Error {
    Error::new(ErrorKind::Backend(reason))
}

/// One line for the whole clean-up, naming what stayed and why.
pub fn outcome_summary(outcomes: &[BranchCleanupOutcome]) -> String {
    let count = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    let deleted = outcomes.iter().filter(|outcome| outcome.deleted()).count();
    let worktrees = outcomes
        .iter()
        .filter(|outcome| outcome.removed_worktree.is_some())
        .count();
    let mut summary = if deleted == outcomes.len() {
        format!("Deleted {}", count(deleted, "branch", "branches"))
    } else {
        format!(
            "Deleted {deleted} of {}",
            count(outcomes.len(), "branch", "branches")
        )
    };
    if worktrees > 0 {
        summary.push_str(&format!(
            " and removed {}",
            count(worktrees, "worktree", "worktrees")
        ));
    }
    let problems: Vec<String> = outcomes
        .iter()
        .filter_map(BranchCleanupOutcome::problem)
        .collect();
    if !problems.is_empty() {
        summary.push_str(&format!(". {}", problems.join("; ")));
    }
    summary
}

/// What was deleted, with the commit that brings each branch back.
pub fn outcome_details(outcomes: &[BranchCleanupOutcome]) -> String {
    let mut lines = String::new();
    for outcome in outcomes {
        if let Some(path) = &outcome.removed_worktree {
            lines.push_str(&format!("Removed worktree {}\n", path.display()));
        }
        if outcome.deleted() {
            lines.push_str(&format!("Deleted {} (was {})\n", outcome.name, outcome.tip));
        }
    }
    lines
}

/// The message after everything went as asked: the summary as its title over
/// what is gone.
pub fn success_message(outcomes: &[BranchCleanupOutcome]) -> String {
    let deleted = outcome_details(outcomes);
    format!("{}\n{}", outcome_summary(outcomes), deleted.trim_end())
}

#[cfg(test)]
mod tests {
    use super::LostCommits::{Counted, Unknown, UnverifiedReflog};

    #[test]
    fn only_a_verified_zero_allows_deletion() {
        assert!(Counted(0).is_none());
        assert!(!Counted(1).is_none());
        assert!(!UnverifiedReflog.is_none());
        assert!(!Unknown.is_none());
    }
}
