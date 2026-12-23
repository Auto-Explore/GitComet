//! Which local branches can go, and deleting the ones the user chose.

use crate::domain::{CommitId, Remote, SubmoduleStatus};
use crate::error::{Error, ErrorKind, WorktreeRemovalBlocker};
use crate::git_flow::branch_keys::clear_branch_keys;
use crate::git_flow::config::FlowConfig;
use crate::git_flow::facts::{open_sibling, read_branch_worktree};
use crate::git_operation::{self, GitOperationContext, GitOperationEvent};
use crate::git_progress::GitProgressMeter;
use crate::services::{CancellationToken, GitRepository, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A branch whose last commit is older counts as inactive: six months.
pub const INACTIVE_AFTER: Duration = Duration::from_secs(183 * 24 * 60 * 60);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CleanupReason {
    /// It tracked a branch that its remote no longer has.
    RemoteDeleted,
    /// The named branch, which the clean-up never offers, contains it.
    MergedInto(String),
    Inactive,
}

/// Commits that are on none of the refs the clean-up leaves alone.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LostCommits {
    Counted(usize),
    Unknown,
}

impl LostCommits {
    pub fn is_none(self) -> bool {
        self == Self::Counted(0)
    }

    /// Whether `now` loses nothing the user did not see in `self`.
    fn covers(self, now: Self) -> bool {
        match (self, now) {
            (Self::Counted(shown), Self::Counted(now)) => now <= shown,
            (Self::Counted(_), Self::Unknown) => false,
            (Self::Unknown, _) => true,
        }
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
            Self::Unreadable => "could not be read",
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
    pub fn blocked(&self) -> Option<CleanupBlocker> {
        self.worktree.as_ref()?.blocked
    }

    pub fn target(&self) -> BranchCleanupTarget {
        BranchCleanupTarget {
            name: self.name.clone(),
            tip: self.tip.clone(),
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

impl BranchCleanupChoice {
    pub fn loses_commits(&self) -> bool {
        self.targets
            .iter()
            .any(|target| !target.lost_commits.is_none())
    }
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
    let request = CleanupRequest {
        kept: kept_branches(repo, cancellation)?,
        inactive_before,
    };
    repo.cleanup_candidates(&request, cancellation)
}

/// The default branch of each remote, what this and the main worktree have
/// checked out, and the Git Flow base branches.
fn kept_branches(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Result<Vec<String>> {
    let branches = repo.list_branches(cancellation)?;
    let remotes = repo.list_remotes(cancellation)?;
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
    let bases = FlowConfig::parse(&repo.git_flow_inputs(cancellation)?.config)
        .config
        .into_iter()
        .flat_map(|config| config.bases)
        .map(|base| base.name);

    let mut kept: Vec<String> = Vec::new();
    for name in defaults
        .chain([current])
        .chain(main_worktree.and_then(|worktree| worktree.branch))
        .chain(bases)
    {
        if !kept.contains(&name) && branches.iter().any(|branch| branch.name == name) {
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
    let rows = candidates(repo, choice.listed_at, cancellation)?;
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
            let row = rows.iter().find(|row| row.name == target.name);
            clean_up(repo, target, row, cancellation)
        })
        .collect())
}

fn clean_up(
    repo: &dyn GitRepository,
    target: &BranchCleanupTarget,
    row: Option<&CleanupBranch>,
    cancellation: &CancellationToken,
) -> BranchCleanupOutcome {
    let mut removed_worktree = None;
    let deleted = may_go(repo, target, row, cancellation).and_then(|()| {
        if let Some(path) = &target.worktree {
            repo.remove_worktree_with_output(path)
                .map_err(|error| removal_error(repo, &target.name, path, error))?;
            removed_worktree = Some(path.clone());
        }
        repo.delete_branch_at(&target.name, &target.tip)
    });
    let reason = |error: Error| match error.kind() {
        ErrorKind::Cancelled => "cancelled".to_string(),
        _ => error.to_string(),
    };
    let result = match deleted {
        Err(error) => BranchCleanupResult::Kept(reason(error)),
        // The branch is gone, so its keys go even when the rest is cancelled.
        Ok(settings) => {
            let keys = clear_branch_keys(repo, &[&target.name], &CancellationToken::new());
            match settings.and(keys) {
                Ok(()) => BranchCleanupResult::Deleted,
                Err(error) => BranchCleanupResult::SettingsLeft(reason(error)),
            }
        }
    };
    BranchCleanupOutcome {
        name: target.name.clone(),
        tip: target.tip.clone(),
        removed_worktree,
        result,
    }
}

/// Git goes on after a file it cannot delete, and forgets the worktree.
fn removal_error(repo: &dyn GitRepository, branch: &str, path: &Path, error: Error) -> Error {
    let whole = path.join(".git").exists()
        && repo
            .branch_worktree(branch)
            .is_ok_and(|worktree| worktree.as_deref() == Some(path));
    if whole {
        return error;
    }
    refusal(format!(
        "only part of its worktree at {} could be removed: {error}",
        path.display()
    ))
}

fn may_go(
    repo: &dyn GitRepository,
    target: &BranchCleanupTarget,
    row: Option<&CleanupBranch>,
    cancellation: &CancellationToken,
) -> Result<()> {
    cancellation.check_cancelled()?;
    let changed = || refusal("it changed since the list was read".into());
    let row = row.ok_or_else(changed)?;
    if row.tip != target.tip || !target.lost_commits.covers(row.lost_commits) {
        return Err(changed());
    }
    // Read now rather than with the rows: removing the worktrees before this
    // one took time, and other programs work in the rest meanwhile.
    match (repo.branch_worktree(&target.name)?, &target.worktree) {
        (now, shown) if now == *shown => {}
        (None, Some(path)) => {
            return Err(refusal(format!(
                "its worktree at {} no longer has it checked out",
                path.display()
            )));
        }
        _ => return Err(refusal("another worktree has it checked out now".into())),
    }
    let Some(path) = &target.worktree else {
        return Ok(());
    };
    let blocked = match row.blocked() {
        Some(blocked) => Some(blocked),
        None => worktree_blocker(repo, &target.name, path, cancellation)?,
    };
    match blocked {
        Some(blocker) => Err(refusal(format!(
            "its worktree at {} {}",
            path.display(),
            blocker.reason()
        ))),
        None => Ok(()),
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
    use super::LostCommits::{Counted, Unknown};

    #[test]
    fn a_branch_may_go_only_while_it_loses_no_more_than_was_shown() {
        let cases = [
            (Counted(2), Counted(2), true),
            (Counted(2), Counted(1), true),
            (Counted(2), Counted(3), false),
            (Counted(2), Unknown, false),
            (Unknown, Counted(3), true),
            (Unknown, Unknown, true),
        ];
        for (shown, now, expected) in cases {
            assert_eq!(shown.covers(now), expected, "{shown:?} then {now:?}");
        }
    }
}
