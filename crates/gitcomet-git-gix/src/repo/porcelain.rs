use super::GixRepo;
use super::remotes::tracking_refs_for_remote_branch;
use crate::util::{
    bytes_to_text_preserving_utf8, git_command_failed_error, git_command_failed_error_with_id,
    git_index_write_cmd_for, path_buf_from_git_bytes, run_git_raw_output, run_git_simple,
    run_git_with_paths, validate_hex_commit_id, validate_ref_like_arg,
};
use gitcomet_core::domain::{CommitId, FileStatusKind, StashEntry, Upstream};
use gitcomet_core::error::{Error, ErrorKind, GitFailure, GitFailureId};
use gitcomet_core::path_utils::{
    canonicalize_or_original, symlink_free_write_target, validated_repo_relative_path,
};
use gitcomet_core::services::{CheckoutRemoteBranchMode, CommitOperationOutcome, GitHooks, Result};
use gix::bstr::ByteSlice as _;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs;
use std::path::{Path, PathBuf};

fn stash_spec(index: usize) -> String {
    format!("stash@{{{index}}}")
}

fn local_branch_ref_name(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// How a worktree holds a local branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BranchHold {
    Head,
    /// HEAD is detached while a rebase or bisect started from the branch.
    Operation,
}

fn worktree_branch_hold(
    repo: &gix::Repository,
    branch_ref_name: &str,
) -> Result<Option<BranchHold>> {
    let branch = branch_ref_name
        .strip_prefix("refs/heads/")
        .unwrap_or(branch_ref_name);
    Ok(branches_held_by(repo)?
        .into_iter()
        .find_map(|(name, hold)| (name == branch).then_some(hold)))
}

/// The local branches `repo`'s worktree holds, the one checked out first.
fn branches_held_by(repo: &gix::Repository) -> Result<Vec<(String, BranchHold)>> {
    let short = |name: &[u8]| {
        name.strip_prefix(b"refs/heads/")
            .map(|name| name.to_str_lossy().into_owned())
    };
    let head_name = crate::refs::head_name(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix head_name: {e}"))).with_source(e)
    })?;
    let mut held: Vec<(String, BranchHold)> = head_name
        .and_then(|name| short(name.as_bstr()))
        .map(|name| (name, BranchHold::Head))
        .into_iter()
        .collect();
    let git_dir = repo.git_dir();
    let lines = |path: &str| -> Result<Vec<Vec<u8>>> {
        match fs::read(git_dir.join(path)) {
            Ok(data) => Ok(data.lines().map(<[u8]>::to_vec).collect()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    };
    // Rebase --update-refs reserves additional branches while HEAD is detached.
    for path in [
        "rebase-merge/head-name",
        "rebase-apply/head-name",
        "rebase-merge/update-refs",
    ] {
        let names = lines(path)?;
        held.extend(
            names
                .iter()
                .filter_map(|name| Some((short(name)?, BranchHold::Operation))),
        );
    }
    held.extend(lines("BISECT_START")?.into_iter().map(|name| {
        let name = name.to_str_lossy().into_owned();
        (name, BranchHold::Operation)
    }));
    Ok(held)
}

/// The worktree holding a local branch, straight from worktree metadata.
#[derive(Clone)]
enum WorktreeHoldingBranch {
    /// Working directory; validate with `validated_worktree` before use.
    Workdir(PathBuf),
    /// Private git dir of a linked worktree whose workdir cannot be resolved.
    Unresolved(PathBuf),
}

impl WorktreeHoldingBranch {
    fn display_path(&self) -> &Path {
        match self {
            Self::Workdir(path) | Self::Unresolved(path) => path,
        }
    }
}

fn branch_in_use_worktree_path(
    repo: &gix::Repository,
    branch: &str,
) -> Result<Option<WorktreeHoldingBranch>> {
    find_branch_holder(repo, branch, false)
}

fn find_branch_holder(
    repo: &gix::Repository,
    branch: &str,
    require_unique: bool,
) -> Result<Option<WorktreeHoldingBranch>> {
    let holders = branch_holders(repo)?.remove(branch).unwrap_or_default();
    if require_unique {
        if holders.iter().any(|holder| !holder.checked_out) {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Finish the Git operation using {branch} first."
            ))));
        }
        if holders.len() > 1 {
            return Err(Error::new(ErrorKind::Backend(
                "Checked out in multiple worktrees.".into(),
            )));
        }
    }
    Ok(holders.into_iter().next().map(|holder| holder.worktree))
}

/// One worktree with a local branch checked out, or in a rebase or bisect.
struct BranchHolder {
    worktree: WorktreeHoldingBranch,
    main: bool,
    locked: bool,
    checked_out: bool,
    in_operation: bool,
}

/// Every local branch some worktree holds, by its short name, with its
/// holders: the main worktree first.
fn branch_holders(repo: &gix::Repository) -> Result<FxHashMap<String, Vec<BranchHolder>>> {
    // `worktrees()` only lists linked worktrees, so start from the owner repo to
    // include the main worktree even when GitComet is opened from a linked one.
    let owner = repo
        .main_repo()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix main_repo: {e}"))))?;
    let mut holders: FxHashMap<String, Vec<BranchHolder>> = FxHashMap::default();
    let mut add = |repo: &gix::Repository, worktree: WorktreeHoldingBranch, main, locked| {
        // A bisect can hold the branch that is also checked out.
        let mut held: FxHashMap<String, (bool, bool)> = FxHashMap::default();
        for (name, hold) in branches_held_by(repo)? {
            let (checked_out, in_operation) = held.entry(name).or_default();
            match hold {
                BranchHold::Head => *checked_out = true,
                BranchHold::Operation => *in_operation = true,
            }
        }
        for (name, (checked_out, in_operation)) in held {
            holders.entry(name).or_default().push(BranchHolder {
                worktree: worktree.clone(),
                main,
                locked,
                checked_out,
                in_operation,
            });
        }
        Ok::<(), Error>(())
    };
    if let Some(workdir) = owner.workdir() {
        let worktree = WorktreeHoldingBranch::Workdir(workdir.to_path_buf());
        add(&owner, worktree, true, false)?;
    }
    let worktrees = owner
        .worktrees()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix worktrees: {e}"))))?;
    for proxy in worktrees {
        let locked = proxy.is_locked();
        let worktree = match proxy.base() {
            Ok(workdir) => WorktreeHoldingBranch::Workdir(workdir),
            Err(_) => WorktreeHoldingBranch::Unresolved(proxy.git_dir().to_path_buf()),
        };
        let linked = proxy
            .into_repo_with_possibly_inaccessible_worktree()
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix open linked worktree: {e}")))
            })?;
        add(&linked, worktree, false, locked)?;
    }
    Ok(holders)
}

/// Who has a local branch checked out, or in a rebase or bisect.
pub(super) enum HeldBranch {
    /// This worktree or the main one.
    Here,
    Linked {
        /// Its working directory, or its private git dir when that is unknown.
        path: PathBuf,
        locked: bool,
        in_operation: bool,
        several: bool,
    },
}

fn cannot_force_update_branch_error(command: &str, branch: &str, worktree: &Path) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        command,
        GitFailureId::CommandFailed,
        Some(128),
        Vec::new(),
        Vec::new(),
        Some(format!(
            "fatal: cannot force update the branch '{branch}' used by worktree at '{}'",
            worktree.display()
        )),
    )))
}

/// Delete `refs/heads/<name>` and its config; the caller checked no worktree
/// holds it. With `expected`, only while the branch is still at that commit.
/// The inner error is the config's, once the ref is gone.
fn delete_local_branch_ref_and_config(
    repo: &gix::Repository,
    name: &str,
    expected: Option<&CommitId>,
) -> Result<Result<()>> {
    let ref_name = local_branch_ref_name(name);
    let deleted = match expected {
        None => crate::refs::delete_named(repo, &ref_name)?,
        Some(tip) => match crate::refs::find_exact(repo, &ref_name)? {
            None => false,
            Some(reference) => {
                let at = reference.target().try_id().map(|id| id.to_string());
                if at.as_deref() != Some(tip.as_ref()) {
                    return Err(Error::new(ErrorKind::Backend(format!(
                        "{name} moved since the list was read"
                    ))));
                }
                // Deletes only while the ref still has the target just read.
                crate::refs::delete(reference)?;
                true
            }
        },
    };
    if !deleted {
        return Err(delete_branch_force_error(format!(
            "error: branch '{name}' not found"
        )));
    }
    let policy = if expected.is_some() {
        LocalConfigEditPolicy::Required
    } else {
        LocalConfigEditPolicy::BestEffortCleanup
    };
    Ok(delete_local_branch_config_section(repo, name, policy))
}

fn delete_local_branch_config_section(
    repo: &gix::Repository,
    branch: &str,
    policy: LocalConfigEditPolicy,
) -> Result<()> {
    edit_local_config_with_policy(repo, policy, |config| {
        let mut removed = false;
        while config
            .remove_section("branch", Some(branch.into()))
            .is_some()
        {
            removed = true;
        }
        Ok(removed)
    })
}

/// Drop `branch.<name>.remote` and `.merge` so the branch tracks nothing.
fn clear_local_branch_upstream(repo: &gix::Repository, branch: &str) -> Result<()> {
    edit_local_config(repo, |config| {
        let Ok(mut section) = config.section_mut("branch", Some(gix::bstr::BStr::new(branch)))
        else {
            return false;
        };
        let mut removed = false;
        for key in ["remote", "merge"] {
            while section.remove(key).is_some() {
                removed = true;
            }
        }
        removed
    })
}

/// Apply `edit` to the local config and write it back when it reports a change.
fn edit_local_config(
    repo: &gix::Repository,
    edit: impl FnOnce(&mut gix::config::File) -> bool,
) -> Result<()> {
    edit_local_config_with_policy(repo, LocalConfigEditPolicy::BestEffortCleanup, |config| {
        Ok(edit(config))
    })
}

/// Atomically apply a required edit to the repository's local config.
/// Unlike branch-deletion cleanup, a missing or locked config is an error.
pub(super) fn edit_local_config_strict(
    repo: &gix::Repository,
    edit: impl FnOnce(&mut gix::config::File) -> Result<bool>,
) -> Result<()> {
    edit_local_config_with_policy(repo, LocalConfigEditPolicy::Required, edit)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LocalConfigEditPolicy {
    BestEffortCleanup,
    Required,
}

fn edit_local_config_with_policy(
    repo: &gix::Repository,
    policy: LocalConfigEditPolicy,
    edit: impl FnOnce(&mut gix::config::File) -> Result<bool>,
) -> Result<()> {
    let config_path = repo.common_dir().join("config");
    // Locks before reading, follows a symlinked config and keeps its mode.
    let mut config = match repo.config_file_mut(&config_path) {
        Ok(config) => config,
        // Git still deletes the branch ref when branch-config cleanup can't
        // take the config lock; it only warns and leaves the config in place.
        Err(e) if e.is_retryable() && policy == LocalConfigEditPolicy::BestEffortCleanup => {
            return Ok(());
        }
        Err(e) => {
            return Err(Error::new(ErrorKind::Backend(format!(
                "gix open local config {}: {e}",
                config_path.display()
            ))));
        }
    };

    if edit(&mut config)? {
        config.commit().map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "write local config {}: {e}",
                config_path.display()
            )))
        })?;
    }

    Ok(())
}

fn delete_branch_force_error(detail: impl Into<String>) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        "git branch -D",
        GitFailureId::CommandFailed,
        Some(1),
        Vec::new(),
        Vec::new(),
        Some(detail.into()),
    )))
}

fn create_branch_error(detail: impl Into<String>) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        "git branch",
        GitFailureId::CommandFailed,
        Some(128),
        Vec::new(),
        Vec::new(),
        Some(detail.into()),
    )))
}

fn branch_already_exists_error(command: &str, branch: &str) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        command,
        GitFailureId::BranchAlreadyExists,
        Some(128),
        Vec::new(),
        Vec::new(),
        Some(format!("fatal: a branch named '{branch}' already exists")),
    )))
}

fn remote_branch_missing_error(command: &str, remote: &str, branch: &str) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        command,
        GitFailureId::CommandFailed,
        Some(128),
        Vec::new(),
        Vec::new(),
        Some(format!(
            "Remote branch {remote}/{branch} no longer exists. Refresh remote branches and try again."
        )),
    )))
}

/// `target` is an arbitrary rev-parse expression - a commit id, a tag, a local
/// branch, or a remote-tracking branch the sidebar may have listed before it
/// was pruned. Only the last is worth a refresh hint.
fn branch_target_missing_error(repo: &gix::Repository, target: &str) -> Error {
    let names_remote_branch = repo.remote_names().iter().any(|remote| {
        target
            .strip_prefix(remote.to_str_lossy().as_ref())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|branch| !branch.is_empty())
    });
    if names_remote_branch {
        create_branch_error(format!(
            "Branch source '{target}' no longer exists. Refresh remote branches and try again."
        ))
    } else {
        create_branch_error(format!("fatal: not a valid object name: '{target}'"))
    }
}

fn resolve_branch_target_commit_id(repo: &gix::Repository, target: &str) -> Result<gix::ObjectId> {
    let object = crate::refs::resolve_required(repo, target)
        .map_err(|error| branch_target_missing_error(repo, target).with_source(error))?
        .object()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix rev-parse {target} object: {e}"
            )))
        })?;
    let object = object.peel_tags_to_end().map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix branch target {target} to commit: {e}"
        )))
    })?;
    if object.kind != gix::object::Kind::Commit {
        return Err(create_branch_error(format!(
            "error: object {} is a {}, not a commit\nfatal: not a valid branch point: '{target}'",
            object.id, object.kind
        )));
    }
    Ok(object.id)
}

fn resolve_stash_commit(repo: &gix::Repository, stash: gix::ObjectId) -> Result<gix::Commit<'_>> {
    repo.find_commit(stash)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix stash commit {stash}: {e}"))))
}

fn stash_untracked_parent_id(stash_commit: &gix::Commit<'_>) -> Option<gix::ObjectId> {
    stash_commit.parent_ids().nth(2).map(|id| id.detach())
}

fn stash_untracked_tree<'repo>(
    repo: &'repo gix::Repository,
    stash: gix::ObjectId,
    untracked_parent_id: Option<gix::ObjectId>,
) -> Result<Option<gix::Tree<'repo>>> {
    let untracked_parent_id = if let Some(id) = untracked_parent_id {
        id
    } else {
        match stash_untracked_parent_id(&resolve_stash_commit(repo, stash)?) {
            Some(id) => id,
            None => return Ok(None),
        }
    };

    repo.find_commit(untracked_parent_id)
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash untracked parent {stash}: {e}"
            )))
        })?
        .tree()
        .map(Some)
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash untracked tree {stash}: {e}"
            )))
        })
}

fn path_blocks_untracked_restore(workdir: &Path, path: &Path) -> bool {
    let mut candidate = workdir.to_path_buf();
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        candidate.push(component.as_os_str());
        match fs::symlink_metadata(&candidate) {
            Ok(metadata) => {
                if components.peek().is_none() || !metadata.is_dir() {
                    return true;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return false,
            Err(_) => return false,
        }
    }
    false
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TreeEntryFingerprint {
    mode: gix::index::entry::Mode,
    id: gix::ObjectId,
}

#[derive(Default)]
struct StashApplyPreflight {
    would_overwrite_worktree_changes: bool,
    untracked_parent_id: Option<gix::ObjectId>,
}

#[derive(Default)]
struct StashUntrackedRestoreConflicts {
    paths: Vec<PathBuf>,
    stashed_contents: FxHashMap<PathBuf, Vec<u8>>,
    untracked_parent_id: Option<gix::ObjectId>,
}

impl StashUntrackedRestoreConflicts {
    fn from_output(stdout: &str, stderr: &str, untracked_parent_id: Option<gix::ObjectId>) -> Self {
        Self {
            paths: untracked_restore_conflict_paths_from_output(stdout, stderr),
            stashed_contents: FxHashMap::default(),
            untracked_parent_id,
        }
    }

    fn has_conflicts(&self) -> bool {
        !self.paths.is_empty()
    }
}

fn tree_entry_fingerprints(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
    context: &str,
) -> Result<FxHashMap<PathBuf, TreeEntryFingerprint>> {
    let index = repo
        .index_from_tree(&tree.id)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("{context}: {e}"))))?;
    let path_backing = index.path_backing();
    let mut entries = FxHashMap::default();
    for entry in index.entries() {
        let path = path_buf_from_git_bytes(entry.path_in(path_backing).as_ref(), context)?;
        entries.insert(
            path,
            TreeEntryFingerprint {
                mode: entry.mode,
                id: entry.id,
            },
        );
    }
    Ok(entries)
}

fn stash_tracked_change_paths(
    repo: &gix::Repository,
    stash_commit: &gix::Commit<'_>,
) -> Result<FxHashSet<PathBuf>> {
    let stash_spec = stash_commit.id;

    let Some(base_parent_id) = stash_commit.parent_ids().next().map(|id| id.detach()) else {
        return Ok(FxHashSet::default());
    };

    let base_tree = repo
        .find_commit(base_parent_id)
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash base parent {stash_spec}: {e}"
            )))
        })?
        .tree()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash base tree {stash_spec}: {e}"
            )))
        })?;
    let stash_tree = stash_commit.tree().map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix stash tracked tree {stash_spec}: {e}"
        )))
    })?;

    let mut base_entries = tree_entry_fingerprints(repo, &base_tree, "gix stash base tree index")?;
    let mut changed_paths = FxHashSet::default();
    for (path, stash_entry) in
        tree_entry_fingerprints(repo, &stash_tree, "gix stash tracked tree index")?
    {
        match base_entries.remove(&path) {
            Some(base_entry) if base_entry == stash_entry => {}
            _ => {
                changed_paths.insert(path);
            }
        }
    }
    changed_paths.extend(base_entries.into_keys());
    Ok(changed_paths)
}

impl GixRepo {
    fn ref_exists_in_repo(repo: &gix::Repository, ref_name: &str) -> Result<bool> {
        Ok(crate::refs::view(repo)?
            .find_exact(ref_name)
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "gix try_find_reference {ref_name}: {e}"
                )))
                .with_source(e)
            })?
            .is_some())
    }

    fn local_branch_exists_in_repo(repo: &gix::Repository, branch: &str) -> Result<bool> {
        let ref_name = local_branch_ref_name(branch);
        Self::ref_exists_in_repo(repo, ref_name.as_str())
    }

    fn local_branch_exists(&self, branch: &str) -> Result<bool> {
        // Branch creation/checkouts can happen while the backend stays open or
        // while another Git process races with us, so always read ref existence
        // from a fresh repo snapshot before deciding how to proceed.
        let repo = self.reopen_repo()?;
        Self::local_branch_exists_in_repo(&repo, branch)
    }

    fn create_local_branch_reference(&self, branch: &str, target: &str) -> Result<()> {
        let mut repo = self.reopen_repo()?;
        if Self::local_branch_exists_in_repo(&repo, branch)? {
            return Err(branch_already_exists_error("git branch", branch));
        }

        let target_id = resolve_branch_target_commit_id(&repo, target)?;
        repo.committer_or_set_generic_fallback()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix committer fallback: {e}"))))?;

        if let Err(e) = crate::refs::create(
            &repo,
            &local_branch_ref_name(branch),
            target_id,
            &format!("branch: Created from {target}"),
        ) {
            if self.local_branch_exists(branch)? {
                return Err(branch_already_exists_error("git branch", branch));
            }
            return Err(Error::new(ErrorKind::Backend(format!(
                "gix create branch {branch}: {e}"
            )))
            .with_source(e));
        }
        Ok(())
    }

    pub(super) fn create_branch_impl(&self, name: &str, target: &CommitId) -> Result<()> {
        validate_ref_like_arg(name, "branch name")?;
        validate_ref_like_arg(target.as_ref(), "branch target")?;
        self.create_local_branch_reference(name, target.as_ref())
    }

    pub(super) fn rename_branch_impl(&self, old_name: &str, new_name: &str) -> Result<()> {
        validate_ref_like_arg(old_name, "branch name")?;
        validate_ref_like_arg(new_name, "branch name")?;
        if self.local_branch_exists(new_name)? {
            return Err(branch_already_exists_error("git branch -m", new_name));
        }

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("branch")
            .arg("-m")
            .arg("--")
            .arg(old_name)
            .arg(new_name);
        match run_git_simple(cmd, "git branch -m") {
            Ok(()) => Ok(()),
            // Another Git process can create the branch after the preflight.
            Err(_) if self.local_branch_exists(new_name)? => {
                Err(branch_already_exists_error("git branch -m", new_name))
            }
            Err(err) => Err(err),
        }
    }

    pub(super) fn is_own_workdir(&self, path: &Path) -> bool {
        path == self.spec.workdir
            || canonicalize_or_original(path.to_path_buf())
                == canonicalize_or_original(self.spec.workdir.clone())
    }

    /// Canonical workdir of a worktree holding `branch`, proven to belong to
    /// this repository. Worktree metadata is untrusted input: git runs in this
    /// path and the app opens it as a tab.
    fn validated_worktree(
        &self,
        repo: &gix::Repository,
        worktree: WorktreeHoldingBranch,
        branch: &str,
    ) -> Result<(PathBuf, gix::Repository)> {
        let WorktreeHoldingBranch::Workdir(path) = worktree else {
            return Err(Error::new(ErrorKind::Backend(format!(
                "the worktree holding branch '{branch}' at '{}' is inaccessible",
                worktree.display_path().display()
            ))));
        };
        let path = canonicalize_or_original(path);
        if !path.is_dir() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "the worktree holding branch '{branch}' at '{}' does not exist",
                path.display()
            ))));
        }
        let holder = crate::open::open_worktree_repo_with(&path, repo.open_options().permissions)
            .map_err(|e| {
            crate::open::map_open_error(e, "gix open worktree holding branch", &path)
        })?;
        let same_repo = canonicalize_or_original(holder.common_dir().to_path_buf())
            == canonicalize_or_original(repo.common_dir().to_path_buf());
        if !same_repo {
            return Err(Error::new(ErrorKind::Backend(format!(
                "the worktree at '{}' does not belong to this repository",
                path.display()
            ))));
        }
        Ok((path, holder))
    }

    pub(super) fn branch_checked_out_in_other_worktree_impl(
        &self,
        name: &str,
    ) -> Result<Option<PathBuf>> {
        validate_ref_like_arg(name, "branch name")?;
        let repo = self.reopen_repo()?;
        let Some(worktree) = branch_in_use_worktree_path(&repo, name)? else {
            return Ok(None);
        };
        if matches!(&worktree, WorktreeHoldingBranch::Workdir(path) if self.is_own_workdir(path)) {
            return Ok(None);
        }
        let (path, _) = self.validated_worktree(&repo, worktree, name)?;
        Ok((!self.is_own_workdir(&path)).then_some(path))
    }

    pub(super) fn unique_branch_holder(
        &self,
        repo: &gix::Repository,
        name: &str,
    ) -> Result<Option<(PathBuf, gix::Repository)>> {
        find_branch_holder(repo, name, true)?
            .map(|worktree| self.validated_worktree(repo, worktree, name))
            .transpose()
    }

    pub(super) fn branch_worktree_impl(&self, name: &str) -> Result<Option<PathBuf>> {
        validate_ref_like_arg(name, "branch name")?;
        let holder = self.unique_branch_holder(&self.reopen_repo()?, name)?;
        Ok(holder.map(|(path, _)| path))
    }

    /// Every local branch some worktree holds, by its short name.
    pub(super) fn held_branches(
        &self,
        repo: &gix::Repository,
    ) -> Result<FxHashMap<String, HeldBranch>> {
        let is_here = |holder: &BranchHolder| {
            holder.main
                || matches!(
                    &holder.worktree,
                    WorktreeHoldingBranch::Workdir(path) if self.is_own_workdir(path)
                )
        };
        let mut held = FxHashMap::default();
        for (name, holders) in branch_holders(repo)? {
            let Some(first) = holders.first() else {
                continue;
            };
            let branch = if holders.iter().any(is_here) {
                HeldBranch::Here
            } else {
                HeldBranch::Linked {
                    path: match &first.worktree {
                        WorktreeHoldingBranch::Workdir(path) => {
                            canonicalize_or_original(path.clone())
                        }
                        WorktreeHoldingBranch::Unresolved(git_dir) => git_dir.clone(),
                    },
                    locked: first.locked,
                    in_operation: first.in_operation,
                    several: holders.len() > 1,
                }
            };
            held.insert(name, branch);
        }
        Ok(held)
    }

    pub(super) fn rename_branch_force_impl(&self, old_name: &str, new_name: &str) -> Result<()> {
        validate_ref_like_arg(old_name, "branch name")?;
        validate_ref_like_arg(new_name, "branch name")?;
        if old_name == new_name {
            return Err(Error::new(ErrorKind::Backend(
                "invalid branch rename: old and new names are the same".to_string(),
            )));
        }

        let repo = self.reopen_repo()?;
        let Some(worktree) = branch_in_use_worktree_path(&repo, new_name)? else {
            let mut cmd = self.git_workdir_cmd();
            cmd.arg("branch")
                .arg("-M")
                .arg("--")
                .arg(old_name)
                .arg(new_name);
            return run_git_simple(cmd, "git branch -M");
        };
        // Only a branch that is HEAD here can be reset in place; one under a
        // rebase or bisect must stay as that operation left it.
        if !matches!(&worktree, WorktreeHoldingBranch::Workdir(path) if self.is_own_workdir(path))
            || worktree_branch_hold(&repo, &local_branch_ref_name(new_name))?
                != Some(BranchHold::Head)
        {
            return Err(cannot_force_update_branch_error(
                "git branch -M",
                new_name,
                worktree.display_path(),
            ));
        }

        // `new_name` is HEAD here: git refuses `-M`, so reset it in place instead.
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("checkout")
            .arg("--no-track")
            .arg("-B")
            .arg(new_name)
            .arg(old_name);
        run_git_simple(cmd, "git checkout -B")?;

        let repo = self.reopen_repo()?;
        if let Some(worktree) = branch_in_use_worktree_path(&repo, old_name)? {
            let (path, _) = self.validated_worktree(&repo, worktree, old_name)?;
            if self.is_own_workdir(&path) {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "branch '{old_name}' is unexpectedly still checked out here"
                ))));
            }
            let mut cmd = git_index_write_cmd_for(&path);
            cmd.arg("checkout").arg("--detach");
            run_git_simple(cmd, "git checkout --detach")?;
        }
        delete_local_branch_ref_and_config(&self.reopen_repo()?, old_name, None)?
    }

    pub(super) fn delete_branch_impl(&self, name: &str) -> Result<()> {
        validate_ref_like_arg(name, "branch name")?;

        let label = "git branch -d";
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("branch").arg("-d").arg("--").arg(name);
        let output = run_git_raw_output(cmd, label)?;
        if output.status.success() {
            return Ok(());
        }
        // Git explains the refusal in translated prose; its rule is checkable.
        if self.branch_is_not_fully_merged(name)? {
            return Err(git_command_failed_error_with_id(
                label,
                output,
                GitFailureId::BranchNotFullyMerged,
            ));
        }
        Err(git_command_failed_error(label, output))
    }

    /// Git's rule for `branch -d`: the tip must be in the branch's upstream,
    /// or in HEAD when it has none. A branch checked out somewhere is refused
    /// for that instead.
    fn branch_is_not_fully_merged(&self, name: &str) -> Result<bool> {
        if branch_in_use_worktree_path(&self.reopen_repo()?, name)?.is_some() {
            return Ok(false);
        }
        let Some(tip) = self.verified_commit(&format!("refs/heads/{name}"))? else {
            return Ok(false);
        };
        let reference = match self.verified_commit(&format!("{name}@{{upstream}}"))? {
            Some(upstream) => upstream,
            None => match self.verified_commit("HEAD")? {
                Some(head) => head,
                None => return Ok(true),
            },
        };
        Ok(!self.commit_is_ancestor_impl(&tip, &reference)?)
    }

    /// The commit `rev` names; exit status 1 from `--verify --quiet` means none.
    fn verified_commit(&self, rev: &str) -> Result<Option<CommitId>> {
        let label = format!("git rev-parse --verify --quiet {rev}^{{commit}}");
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("rev-parse")
            .arg("--verify")
            .arg("--quiet")
            .arg(format!("{rev}^{{commit}}"));
        let output = run_git_raw_output(cmd, &label)?;
        match output.status.code() {
            Some(0) => {
                let id = CommitId(bytes_to_text_preserving_utf8(&output.stdout).trim().into());
                validate_hex_commit_id(&id)?;
                Ok(Some(id))
            }
            Some(1) => Ok(None),
            _ => Err(git_command_failed_error(&label, output)),
        }
    }

    pub(super) fn delete_unheld_branch(
        &self,
        name: &str,
        expected: Option<&CommitId>,
    ) -> Result<Result<()>> {
        validate_ref_like_arg(name, "branch name")?;

        let repo = self.reopen_repo()?;
        if let Some(worktree) = branch_in_use_worktree_path(&repo, name)? {
            return Err(delete_branch_force_error(format!(
                "error: cannot delete branch '{name}' used by worktree at '{}'",
                worktree.display_path().display()
            )));
        }
        delete_local_branch_ref_and_config(&repo, name, expected)
    }

    pub(super) fn checkout_branch_impl(&self, name: &str) -> Result<()> {
        validate_ref_like_arg(name, "branch name")?;

        let mut cmd = self.git_index_write_cmd();
        // The trailing `--` makes `name` a branch or nothing: without it a
        // branch that no longer exists falls back to restoring a file of that
        // name and silently discards its edits.
        cmd.arg("checkout").arg(name).arg("--");
        run_git_simple(cmd, "git checkout")
    }

    /// `git checkout --no-track -B <name> <target>`: create the branch at
    /// `target`, or reset an existing branch of that name to `target`, then
    /// check it out. Also handles the branch checked out in this worktree,
    /// which a `git branch -f` + `git checkout` pair cannot. Like a fresh
    /// branch, the result tracks nothing: any upstream the existing branch had
    /// is cleared.
    pub(super) fn create_branch_force_and_checkout_impl(
        &self,
        name: &str,
        target: &CommitId,
    ) -> Result<()> {
        validate_ref_like_arg(name, "branch name")?;
        validate_ref_like_arg(target.as_ref(), "branch target")?;

        let mut cmd = self.git_index_write_cmd();
        cmd.arg("checkout")
            .arg("--no-track")
            .arg("-B")
            .arg(name)
            .arg(target.as_ref());
        run_git_simple(cmd, "git checkout -B")?;
        clear_local_branch_upstream(&self.reopen_repo()?, name)
    }

    pub(super) fn checkout_remote_branch_impl(
        &self,
        remote: &str,
        branch: &str,
        local_branch: &str,
        mode: CheckoutRemoteBranchMode,
    ) -> Result<()> {
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(branch, "branch name")?;
        validate_ref_like_arg(local_branch, "branch name")?;

        let upstream = Upstream {
            remote: remote.to_string(),
            branch: branch.to_string(),
        };
        let tracking_ref = self.live_tracking_ref(&upstream, "git checkout --track")?;

        let mut cmd = self.git_index_write_cmd();
        cmd.arg("checkout")
            .arg("--track")
            .arg(match mode {
                CheckoutRemoteBranchMode::Create => "-b",
                CheckoutRemoteBranchMode::Overwrite => "-B",
            })
            .arg(local_branch)
            .arg(tracking_ref);
        run_git_simple(cmd, "git checkout --track")
    }

    /// The one remote-tracking ref of `upstream` that exists; `command` labels the failure.
    pub(super) fn live_tracking_ref(&self, upstream: &Upstream, command: &str) -> Result<String> {
        let repo = self.reopen_repo()?;
        let mut live_tracking_refs = Vec::new();
        for tracking_ref in tracking_refs_for_remote_branch(&repo, upstream)? {
            if Self::ref_exists_in_repo(&repo, tracking_ref.as_str())? {
                live_tracking_refs.push(tracking_ref);
            }
        }
        let [tracking_ref] = live_tracking_refs.as_slice() else {
            return Err(remote_branch_missing_error(
                command,
                &upstream.remote,
                &upstream.branch,
            ));
        };
        Ok(tracking_ref.clone())
    }

    pub(super) fn checkout_commit_impl(&self, id: &CommitId) -> Result<()> {
        validate_hex_commit_id(id)?;

        let mut cmd = self.git_index_write_cmd();
        cmd.arg("checkout").arg(id.as_ref());
        run_git_simple(cmd, "git checkout <commit>")
    }

    pub(super) fn stash_create_impl(&self, message: &str, include_untracked: bool) -> Result<()> {
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("stash").arg("push");
        if include_untracked {
            cmd.arg("-u");
        }
        if !message.is_empty() {
            cmd.arg("-m").arg(message);
        }
        run_git_simple(cmd, "git stash push")
    }

    pub(super) fn stash_list_impl(&self) -> Result<Vec<StashEntry>> {
        let repo = self.repo();
        super::log::stash_reflog_entries(&repo)
    }

    fn stash_object_id(&self, commit: &CommitId) -> Result<gix::ObjectId> {
        super::object_id_from_commit_id(commit, self.repo().object_hash())
            .ok_or_else(|| Error::new(ErrorKind::Backend("Expected a full stash commit ID".into())))
    }

    pub(super) fn stash_apply_impl(&self, commit: &CommitId) -> Result<()> {
        let stash = self.stash_object_id(commit)?;
        let preflight = self.stash_apply_preflight(stash);
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("-c")
            .arg("core.quotePath=false")
            .arg("stash")
            .arg("apply")
            .arg(stash.to_string());
        let output = run_git_raw_output(cmd, "git stash apply")?;

        if output.status.success() {
            return Ok(());
        }

        let stdout = bytes_to_text_preserving_utf8(&output.stdout);
        let stderr = bytes_to_text_preserving_utf8(&output.stderr);
        let untracked_restore_conflicts = if preflight.would_overwrite_worktree_changes {
            StashUntrackedRestoreConflicts::default()
        } else {
            self.stash_untracked_restore_conflicts(
                stash,
                preflight.untracked_parent_id,
                &stdout,
                &stderr,
            )
        };
        let failure_id = stash_apply_failure_id(
            preflight.would_overwrite_worktree_changes,
            untracked_restore_conflicts.has_conflicts(),
        );

        if failure_id == GitFailureId::UntrackedRestoreConflict {
            // Best-effort merge markers for collided untracked files should never
            // mask the original stash-apply failure we want to surface.
            let _ = self
                .merge_untracked_restore_conflicts_from_stash(stash, untracked_restore_conflicts);
        }

        let detail = stash_apply_failure_detail(&stdout, &stderr);
        Err(Error::new(ErrorKind::Git(
            GitFailure::new(
                "git stash apply",
                failure_id,
                output.status.code(),
                output.stdout,
                output.stderr,
                detail,
            )
            .with_auth_outcome(output.auth_outcome),
        )))
    }

    pub(super) fn stash_drop_impl(&self, index: usize) -> Result<()> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("stash").arg("drop").arg(stash_spec(index));
        run_git_simple(cmd, "git stash drop")
    }

    pub(super) fn stash_apply_on_new_branch_impl(
        &self,
        name: &str,
        commit: &CommitId,
    ) -> Result<()> {
        validate_ref_like_arg(name, "branch name")?;
        // Git implicitly drops a stash named by position, even when a
        // checkout hook has changed which entry occupies that position.
        let stash = self.stash_object_id(commit)?;
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("stash")
            .arg("branch")
            .arg(name)
            .arg(stash.to_string());
        run_git_simple(cmd, "git stash branch")
    }

    pub(super) fn stage_impl(&self, paths: &[&Path]) -> Result<()> {
        if paths.is_empty() {
            return run_git_with_paths(
                || self.git_index_write_cmd(),
                "git add",
                &["add", "-A"],
                paths,
            );
        }
        // As a pathspec, a file's path also names everything under a directory
        // that replaced it, so `git add` would add that directory's files too.
        // Staging the file stages its deletion and nothing else.
        let replaced = self.files_replaced_by_directories(paths)?;
        let (deletions, others): (Vec<&Path>, Vec<&Path>) =
            paths.iter().partition(|path| replaced.contains(*path));
        if !deletions.is_empty() {
            run_git_with_paths(
                || self.git_index_write_cmd(),
                "git rm --cached",
                &["rm", "--cached", "--quiet"],
                &deletions,
            )?;
        }
        if !others.is_empty() {
            run_git_with_paths(
                || self.git_index_write_cmd(),
                "git add",
                &["add", "-A"],
                &others,
            )?;
        }
        Ok(())
    }

    /// The `paths` the index holds as a file (stage 0, not a submodule) while
    /// the working tree has a directory there.
    fn files_replaced_by_directories<'a>(&self, paths: &[&'a Path]) -> Result<Vec<&'a Path>> {
        let directories: Vec<&Path> = paths
            .iter()
            .copied()
            .filter(|path| {
                fs::symlink_metadata(self.spec.workdir.join(path))
                    .is_ok_and(|metadata| metadata.is_dir())
            })
            .collect();
        if directories.is_empty() {
            return Ok(directories);
        }
        let index = super::status::current_index(&self.repo())?;
        let mut replaced = Vec::new();
        for path in directories {
            let key = gix::path::into_bstr(path).map_err(|error| {
                Error::new(ErrorKind::Backend(format!(
                    "encoding path {}: {error}",
                    path.display()
                )))
            })?;
            let key = gix::path::to_unix_separators_on_windows(key);
            if index.entry_by_path(key.as_ref()).is_some_and(|entry| {
                entry.stage_raw() == 0 && entry.mode != gix::index::entry::Mode::COMMIT
            }) {
                replaced.push(path);
            }
        }
        Ok(replaced)
    }

    fn merge_untracked_restore_conflicts_from_stash(
        &self,
        stash: gix::ObjectId,
        conflicts: StashUntrackedRestoreConflicts,
    ) -> Result<()> {
        let mut stashed_contents = conflicts.stashed_contents;
        if conflicts
            .paths
            .iter()
            .any(|path| !stashed_contents.contains_key(path))
        {
            let repo = self.reopen_repo()?;
            let tree = stash_untracked_tree(&repo, stash, conflicts.untracked_parent_id)?;
            for path in &conflicts.paths {
                if stashed_contents.contains_key(path) {
                    continue;
                }
                stashed_contents.insert(
                    path.clone(),
                    stash_untracked_blob_bytes(tree.as_ref(), path)?,
                );
            }
        }

        for path in conflicts.paths {
            // The paths may come from Git's error text, not a validated tree:
            // never follow one out of the worktree or into `.git`.
            let Ok(relative) = validated_repo_relative_path(&path) else {
                continue;
            };
            // A symlink at or above the path has no text of its own to merge,
            // and reading and writing through it would rewrite its target.
            let Ok(ours_path) = symlink_free_write_target(&self.spec.workdir, &relative) else {
                continue;
            };
            if !ours_path.exists() {
                continue;
            }

            let ours_bytes = fs::read(&ours_path).map_err(|error| {
                Error::from(error).with_context("read untracked stash conflict", Some(&ours_path))
            })?;
            let theirs_bytes = stashed_contents.remove(&path).ok_or_else(|| {
                stash_apply_error(
                    GitFailureId::UntrackedRestoreConflict,
                    format!("could not read stashed untracked file {}", path.display()),
                )
            })?;
            if ours_bytes == theirs_bytes {
                continue;
            }

            let ours_text = std::str::from_utf8(&ours_bytes).map_err(|_| {
                stash_apply_error(
                    GitFailureId::UntrackedRestoreConflict,
                    format!(
                        "cannot merge binary/local non-utf8 untracked file {}",
                        path.display()
                    ),
                )
            })?;
            let theirs_text = std::str::from_utf8(&theirs_bytes).map_err(|_| {
                stash_apply_error(
                    GitFailureId::UntrackedRestoreConflict,
                    format!(
                        "cannot merge binary/stashed non-utf8 untracked file {}",
                        path.display()
                    ),
                )
            })?;

            let merged_text = build_untracked_conflict_markers(ours_text, theirs_text);
            fs::write(&ours_path, merged_text).map_err(|error| {
                Error::from(error).with_context("write untracked stash conflict", Some(&ours_path))
            })?;
        }

        Ok(())
    }

    fn stash_untracked_restore_conflicts(
        &self,
        stash: gix::ObjectId,
        untracked_parent_id: Option<gix::ObjectId>,
        stdout: &str,
        stderr: &str,
    ) -> StashUntrackedRestoreConflicts {
        self.try_stash_untracked_restore_conflicts(stash, untracked_parent_id)
            .unwrap_or_else(|_| {
                StashUntrackedRestoreConflicts::from_output(stdout, stderr, untracked_parent_id)
            })
    }

    fn try_stash_untracked_restore_conflicts(
        &self,
        stash: gix::ObjectId,
        untracked_parent_id: Option<gix::ObjectId>,
    ) -> Result<StashUntrackedRestoreConflicts> {
        let repo = self.reopen_repo()?;
        let Some(tree) = stash_untracked_tree(&repo, stash, untracked_parent_id)? else {
            return Ok(StashUntrackedRestoreConflicts {
                untracked_parent_id,
                ..Default::default()
            });
        };

        let mut conflicts =
            stash_untracked_restore_conflicts_from_tree(&repo, &tree, &self.spec.workdir)?;
        conflicts.untracked_parent_id = untracked_parent_id;
        Ok(conflicts)
    }

    fn worktree_overwrite_blocker_paths(&self) -> Result<FxHashSet<PathBuf>> {
        let status = self.status_impl()?;
        Ok(status
            .unstaged
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    FileStatusKind::Modified
                        | FileStatusKind::Added
                        | FileStatusKind::Deleted
                        | FileStatusKind::Renamed
                        // `git stash apply` also refuses to start when tracked
                        // stash payload would overwrite an untracked path.
                        | FileStatusKind::Untracked
                )
            })
            .map(|entry| entry.path.clone())
            .collect())
    }

    fn stash_apply_preflight(&self, stash: gix::ObjectId) -> StashApplyPreflight {
        self.try_stash_apply_preflight(stash).unwrap_or_default()
    }

    fn try_stash_apply_preflight(&self, stash: gix::ObjectId) -> Result<StashApplyPreflight> {
        let worktree_overwrite_blockers = self.worktree_overwrite_blocker_paths()?;
        if worktree_overwrite_blockers.is_empty() {
            return Ok(StashApplyPreflight::default());
        }

        let repo = self.reopen_repo()?;
        let stash_commit = resolve_stash_commit(&repo, stash)?;
        let tracked_change_paths = stash_tracked_change_paths(&repo, &stash_commit)?;

        let would_overwrite_worktree_changes = super::status::overlapping_index_path(
            &tracked_change_paths,
            &worktree_overwrite_blockers,
        )
        .is_some();

        Ok(StashApplyPreflight {
            would_overwrite_worktree_changes,
            untracked_parent_id: stash_untracked_parent_id(&stash_commit),
        })
    }

    pub(super) fn unstage_impl(&self, paths: &[&Path]) -> Result<()> {
        let repo = self.repo();
        let head = super::history::gix_head_id_or_none(&repo)?;

        // Unstaging changes what is staged. It must never touch a merge in
        // progress: resetting an unmerged path collapses its stage 1/2/3 entries
        // to HEAD, so the file stops being conflicted and reappears as an
        // ordinary modification still full of conflict markers — and a bare
        // `git reset` additionally clears MERGE_HEAD, silently aborting the
        // merge. Conflicted paths are therefore left exactly as they are.
        let conflicted: FxHashSet<PathBuf> = super::status::gix_unmerged_conflicts(&repo)?
            .into_iter()
            .map(|(path, _)| path)
            .collect();

        // A reset can replace a directory with a file or the reverse. Check
        // both directions after expanding renames, before the first batch.
        let reset_paths = |paths: &[&Path]| {
            if paths.is_empty() {
                return Ok(());
            }
            if !conflicted.is_empty()
                && let Some(conflict) = super::status::overlapping_index_path(
                    &paths.iter().copied().collect(),
                    &conflicted,
                )
            {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "Cannot unstage these changes without resetting the conflict at {}.",
                    conflict.display()
                ))));
            }
            run_git_with_paths(
                || self.git_index_write_cmd(),
                "git reset HEAD",
                &["reset", "HEAD"],
                paths,
            )
        };

        if paths.is_empty() {
            if head.is_some() {
                // A bare `git reset` would also end a conflict-free operation
                // in progress (a resolved merge, a stopped revert).
                if conflicted.is_empty() && !self.operation_state_on_disk()? {
                    let mut cmd = self.git_index_write_cmd();
                    cmd.arg("reset");
                    return run_git_simple(cmd, "git reset");
                }

                // Enumerated from the index rather than from the status list:
                // the latter reports a staged rename as its destination alone,
                // and resetting only that half leaves the source path's staged
                // deletion behind. Conflicted paths are excluded there too, so
                // this is exactly the set "unstage everything" may act on — and
                // a path-limited `git reset` only rewrites those index entries,
                // leaving MERGE_HEAD and every worktree file untouched.
                let staged = self.staged_index_paths_impl()?;
                let staged_paths: Vec<&Path> = staged.iter().map(|path| path.as_path()).collect();
                return reset_paths(&staged_paths);
            }

            let mut cmd = self.git_index_write_cmd();
            cmd.arg("rm").arg("--cached").arg("-r").arg("--").arg(".");
            return run_git_simple(cmd, "git rm --cached -r");
        }

        let mut requested: Vec<&Path> = paths
            .iter()
            .copied()
            .filter(|path| !conflicted.contains(*path))
            .collect();
        if requested.is_empty() {
            return Ok(());
        }

        if let Some(head) = head {
            let sources = self.staged_rename_sources(&repo, head, &requested)?;
            requested.extend(sources.iter().map(PathBuf::as_path));
            reset_paths(&requested)
        } else {
            run_git_with_paths(
                || self.git_index_write_cmd(),
                "git rm --cached",
                &["rm", "--cached"],
                &requested,
            )
        }
    }

    fn commit_identity_impl(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        amend: bool,
        hooks: GitHooks,
    ) -> Result<()> {
        let merge_in_progress = self.merge_in_progress_for_commit()?;
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("commit");
        if amend {
            self.refuse_amending_annex_adjustment()?;
            cmd.arg("--amend");
        }
        if let Some(identity) = identity {
            identity.apply(&mut cmd)?;
        }
        if merge_in_progress {
            cmd.arg("--allow-empty");
        }
        if hooks.skipped() {
            cmd.arg("--no-verify");
        }
        cmd.arg("-m").arg(message);
        let mut label = String::from(if amend {
            "git commit --amend"
        } else if merge_in_progress {
            "git commit --allow-empty"
        } else {
            "git commit"
        });
        if hooks.skipped() {
            label.push_str(" --no-verify");
        }
        run_git_simple(cmd, &label)
    }

    pub(super) fn commit_with_outcome_impl(&self, message: &str) -> Result<CommitOperationOutcome> {
        self.with_commit_outcome(|| self.commit_identity_impl(message, None, false, GitHooks::Run))
    }

    fn merge_in_progress_for_commit(&self) -> Result<bool> {
        let repo = self.repo();
        Ok(crate::refs::operation_state(&repo)? == Some(gix::state::InProgress::Merge))
    }

    pub(super) fn commit_amend_impl(&self, message: &str) -> Result<()> {
        self.commit_identity_impl(message, None, true, GitHooks::Run)
    }

    pub(super) fn commit_with_identity_impl(
        &self,
        message: &str,
        identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        amend: bool,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        self.with_commit_outcome(|| self.commit_identity_impl(message, identity, amend, hooks))
    }

    pub(super) fn commit_amend_with_outcome_impl(
        &self,
        message: &str,
    ) -> Result<CommitOperationOutcome> {
        self.with_commit_outcome(|| self.commit_amend_impl(message))
    }

    /// Runs a commit, with the branch and HEAD before and after it.
    pub(super) fn with_commit_outcome(
        &self,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<CommitOperationOutcome> {
        let local_branch = self.current_branch_name()?;
        let pre_head = self.head_commit_id_impl()?;
        commit()?;
        Ok(CommitOperationOutcome {
            local_branch,
            pre_head,
            post_head: self.head_commit_id_impl()?,
        })
    }
}

fn stash_untracked_restore_conflicts_from_tree(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
    workdir: &Path,
) -> Result<StashUntrackedRestoreConflicts> {
    let tree_index = repo.index_from_tree(&tree.id).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix stash untracked index: {e}"
        )))
    })?;
    let path_backing = tree_index.path_backing();

    let mut conflicts = StashUntrackedRestoreConflicts::default();
    for entry in tree_index.entries() {
        let path = path_buf_from_git_bytes(
            entry.path_in(path_backing).as_ref(),
            "gix stash untracked path",
        )?;
        if !path_blocks_untracked_restore(workdir, &path) {
            continue;
        }

        conflicts
            .stashed_contents
            .insert(path.clone(), stash_untracked_blob_bytes(Some(tree), &path)?);
        conflicts.paths.push(path);
    }

    Ok(conflicts)
}

fn stash_untracked_blob_bytes(tree: Option<&gix::Tree<'_>>, path: &Path) -> Result<Vec<u8>> {
    let Some(tree) = tree else {
        return Err(stash_apply_error(
            GitFailureId::UntrackedRestoreConflict,
            format!("could not read stashed untracked file {}", path.display()),
        ));
    };
    let Some(entry) = tree.lookup_entry_by_path(path).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix stash untracked lookup {}: {e}",
            path.display()
        )))
    })?
    else {
        return Err(stash_apply_error(
            GitFailureId::UntrackedRestoreConflict,
            format!("could not read stashed untracked file {}", path.display()),
        ));
    };

    let mut blob = entry
        .object()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash untracked object {}: {e}",
                path.display()
            )))
        })?
        .try_into_blob()
        .map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix stash untracked blob {}: {e}",
                path.display()
            )))
        })?;
    Ok(blob.take_data())
}

fn stash_apply_failure_id(
    would_overwrite_tracked_changes: bool,
    has_untracked_restore_conflicts: bool,
) -> GitFailureId {
    if would_overwrite_tracked_changes {
        GitFailureId::WorktreeWouldBeOverwritten
    } else if has_untracked_restore_conflicts {
        GitFailureId::UntrackedRestoreConflict
    } else {
        GitFailureId::StashApplyConflict
    }
}

fn stash_apply_failure_detail(stdout: &str, stderr: &str) -> Option<String> {
    let detail = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    (!detail.is_empty()).then(|| detail.to_string())
}

fn stash_apply_error(id: GitFailureId, detail: impl Into<String>) -> Error {
    Error::new(ErrorKind::Git(GitFailure::new(
        "git stash apply",
        id,
        None,
        Vec::new(),
        Vec::new(),
        Some(detail.into()),
    )))
}

fn untracked_restore_conflict_paths_from_output(stdout: &str, stderr: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = FxHashSet::default();
    let suffix = " already exists, no checkout";
    for line in stderr.lines().chain(stdout.lines()) {
        let Some(mut path) = line.trim().strip_suffix(suffix) else {
            continue;
        };
        path = path.trim();
        if let Some(stripped) = path.strip_prefix("error: ") {
            path = stripped.trim();
        } else if let Some(stripped) = path.strip_prefix("fatal: ") {
            path = stripped.trim();
        }
        if let Some(stripped) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
            path = stripped;
        } else if let Some(stripped) = path.strip_prefix('\'').and_then(|p| p.strip_suffix('\'')) {
            path = stripped;
        }
        if path.is_empty() {
            continue;
        }
        if seen.insert(path.to_string()) {
            out.push(PathBuf::from(path));
        }
    }
    out
}

fn build_untracked_conflict_markers(current: &str, stashed: &str) -> String {
    let mut out = String::new();
    out.push_str("<<<<<<< Current file\n");
    out.push_str(current);
    if !current.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("=======\n");
    out.push_str(stashed);
    if !stashed.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(">>>>>>> Stashed file\n");
    out
}

#[cfg(test)]
mod tests {
    use super::{
        GixRepo, StashUntrackedRestoreConflicts, build_untracked_conflict_markers,
        path_blocks_untracked_restore, stash_apply_failure_id,
        untracked_restore_conflict_paths_from_output,
    };
    use gitcomet_core::error::GitFailureId;
    use std::path::PathBuf;
    use std::{fs, path::Path};

    /// The conflict paths can come from Git's error text rather than a tree gix
    /// validated, so the merge must refuse any path that leaves the worktree or
    /// enters `.git` before it reads or writes it.
    #[test]
    fn untracked_restore_merge_never_writes_outside_the_worktree_or_into_git_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workdir = dir.path().join("work");
        fs::create_dir_all(&workdir).expect("create worktree");
        let git = gix::init(&workdir).expect("init repository");
        // All contents are supplied below. No stash object needs to be read.
        let stash = gix::ObjectId::null(git.object_hash());
        let repo = GixRepo::new(workdir.clone(), git.into_sync()).expect("open repository");
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, "victim\n").expect("write file outside the worktree");
        let git_config = workdir.join(".git").join("config");
        let config_before = fs::read(&git_config).expect("read git config");
        let inside = workdir.join("inside.txt");
        fs::write(&inside, "current\n").expect("write file inside the worktree");

        let paths = vec![
            PathBuf::from("../outside.txt"),
            outside.clone(),
            PathBuf::from(".git/config"),
            PathBuf::from("inside.txt"),
        ];
        let conflicts = StashUntrackedRestoreConflicts {
            stashed_contents: paths
                .iter()
                .map(|path| (path.clone(), b"attacker\n".to_vec()))
                .collect(),
            paths,
            untracked_parent_id: None,
        };
        repo.merge_untracked_restore_conflicts_from_stash(stash, conflicts)
            .expect("merge only paths inside the worktree");

        assert_eq!(
            fs::read_to_string(&inside).expect("read file inside the worktree"),
            build_untracked_conflict_markers("current\n", "attacker\n"),
        );
        assert_eq!(
            fs::read_to_string(&outside).expect("read file outside the worktree"),
            "victim\n",
            "the merge wrote conflict markers into a file outside the worktree"
        );
        assert_eq!(
            fs::read(&git_config).expect("read git config"),
            config_before,
            "the merge wrote conflict markers into .git/config"
        );
    }

    #[test]
    fn parses_untracked_restore_conflict_paths_with_optional_error_prefixes() {
        let stderr = "error: Cargo.toml.orig already exists, no checkout\n";
        let paths = untracked_restore_conflict_paths_from_output("", stderr);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], Path::new("Cargo.toml.orig"));
    }

    #[test]
    fn parses_untracked_restore_conflict_paths_with_quoted_paths() {
        let stderr = "\"docs/a file.txt\" already exists, no checkout\n";
        let paths = untracked_restore_conflict_paths_from_output("", stderr);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], Path::new("docs/a file.txt"));
    }

    #[test]
    fn stash_apply_failure_id_classifies_preflight_cases() {
        assert_eq!(
            stash_apply_failure_id(true, true),
            GitFailureId::WorktreeWouldBeOverwritten
        );
        assert_eq!(
            stash_apply_failure_id(true, false),
            GitFailureId::WorktreeWouldBeOverwritten
        );
        assert_eq!(
            stash_apply_failure_id(false, true),
            GitFailureId::UntrackedRestoreConflict
        );
        assert_eq!(
            stash_apply_failure_id(false, false),
            GitFailureId::StashApplyConflict
        );
    }

    #[test]
    fn untracked_restore_conflict_paths_dedups_and_skips_empty_entries() {
        let stderr = concat!(
            "fatal: 'docs/a file.txt' already exists, no checkout\n",
            "error: 'docs/a file.txt' already exists, no checkout\n",
            "\"\" already exists, no checkout\n",
        );
        let stdout = "docs/b file.txt already exists, no checkout\n";
        let paths = untracked_restore_conflict_paths_from_output(stdout, stderr);
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], Path::new("docs/a file.txt"));
        assert_eq!(paths[1], Path::new("docs/b file.txt"));
    }

    #[test]
    fn path_blocks_untracked_restore_detects_existing_path_and_file_ancestor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workdir = dir.path();
        fs::write(workdir.join("existing.txt"), "existing").expect("write existing file");
        fs::write(workdir.join("docs"), "file ancestor").expect("write blocking ancestor");

        assert!(path_blocks_untracked_restore(
            workdir,
            Path::new("existing.txt"),
        ));
        assert!(path_blocks_untracked_restore(
            workdir,
            Path::new("docs/a.txt"),
        ));
        assert!(!path_blocks_untracked_restore(
            workdir,
            Path::new("nested/missing.txt"),
        ));
    }

    #[test]
    fn a_restore_overlaps_an_equal_path_or_one_inside_the_other() {
        let set = |paths: &[&str]| -> rustc_hash::FxHashSet<PathBuf> {
            paths.iter().map(PathBuf::from).collect()
        };
        let overlaps = |restored: &[&str], dirty: &[&str]| {
            super::super::status::overlapping_index_path(&set(restored), &set(dirty)).is_some()
        };
        assert!(overlaps(&["a.txt"], &["a.txt"]));
        assert!(overlaps(&["docs/a.txt"], &["docs"]));
        assert!(overlaps(&["docs"], &["docs/a.txt"]));
        assert!(overlaps(&["x", "deep/er/file.txt"], &["y", "deep"]));
        assert!(!overlaps(&["docs/a.txt"], &["docs/b.txt"]));
        // A shared name prefix is not a shared directory.
        assert!(!overlaps(&["docs2/a.txt"], &["docs"]));
        assert!(!overlaps(&["docs"], &["docs2/a.txt"]));
        assert!(!overlaps(&[], &["a.txt"]));
        assert!(!overlaps(&["a.txt"], &[]));
    }

    #[test]
    fn build_untracked_conflict_markers_appends_missing_newlines() {
        let merged = build_untracked_conflict_markers("ours", "theirs");
        assert_eq!(
            merged,
            concat!(
                "<<<<<<< Current file\n",
                "ours\n",
                "=======\n",
                "theirs\n",
                ">>>>>>> Stashed file\n"
            )
        );
    }
}
