use super::super::GixRepo;
use super::super::large_files::annex_in_use;
use super::super::status::overlapping_index_path;
use super::blocked;
use crate::util::{
    git_workdir_cmd_for, path_buf_from_git_bytes, push_read_only_diff_flags,
    run_git_capture_bytes_cancellable,
};
use gitcomet_core::annex::adjusted_branch;
use gitcomet_core::domain::{CommitId, FileStatusKind, Upstream};
use gitcomet_core::path_utils::{symlink_free_write_target, validated_repo_relative_path};
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::ByteSlice as _;
use rustc_hash::FxHashSet;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Checkouts {
    paths: BTreeMap<String, Vec<PathBuf>>,
    held: BTreeMap<String, String>,
    pub issues: Vec<super::SyncIssue>,
}

impl Checkouts {
    pub fn read(handle: &GixRepo, cancellation: &CancellationToken) -> Result<Self> {
        let mut result = Self::default();
        for tree in handle.list_worktrees_cancellable_impl(cancellation)? {
            cancellation.check_cancelled()?;
            if tree.bare {
                continue;
            }
            if tree.detached || tree.branch.is_none() {
                result.issues.push(super::SyncIssue {
                    worktree: Some(tree.path.clone()),
                    reason: "HEAD is detached. No branch is checked out here.".into(),
                });
                if tree.missing || !tree.path.is_dir() {
                    continue;
                }
            }
            if let Some(name) = &tree.branch {
                result.add_path(name, &tree.path);
                if tree
                    .head
                    .as_ref()
                    .is_none_or(|id| id.as_ref().bytes().all(|byte| byte == b'0'))
                {
                    result.issues.push(super::SyncIssue {
                        worktree: Some(tree.path.clone()),
                        reason: format!("{name} has no commits to fast-forward."),
                    });
                }
                if tree.missing || !tree.path.is_dir() {
                    result.held.insert(
                        name.clone(),
                        format!("The worktree folder {} is missing.", tree.path.display()),
                    );
                    continue;
                }
            }
            result
                .inspect(handle, &tree.path, tree.branch.as_deref())
                .map_err(|error| error.with_context("Verify worktree", Some(&tree.path)))?;
        }
        let adjusted: Vec<_> = result
            .paths
            .iter()
            .filter_map(|(name, paths)| {
                let (base, _) = adjusted_branch(name)?;
                Some((base.to_owned(), name.clone(), paths.clone()))
            })
            .collect();
        if !adjusted.is_empty() && annex_in_use(&handle.reopen_repo()?) {
            for (base, name, paths) in adjusted {
                for path in paths {
                    result.add_path(&base, &path);
                }
                result.held.insert(
                    base,
                    format!("Use git-annex to update the adjusted checkout {name}."),
                );
            }
        }
        Ok(result)
    }

    fn add_path(&mut self, branch: &str, path: &Path) {
        let paths = self.paths.entry(branch.to_owned()).or_default();
        if !paths.iter().any(|entry| entry == path) {
            paths.push(path.to_owned());
            paths.sort_unstable();
        }
    }

    fn reserve(&mut self, name: &str, path: &Path) {
        self.add_path(name, path);
        self.held.insert(
            name.to_owned(),
            "Finish the Git operation in this worktree first.".to_owned(),
        );
    }

    fn inspect(&mut self, handle: &GixRepo, path: &Path, branch: Option<&str>) -> Result<()> {
        let repo =
            crate::open::open_worktree_repo_with(path, handle.repo().open_options().permissions)
                .map_err(crate::refs::failure)?;
        if super::common_dir(&repo)? != handle.common_dir_impl()
            || repo.workdir().map(Path::canonicalize).transpose()?.as_ref()
                != Some(&path.canonicalize()?)
        {
            return Err(blocked("The worktree now belongs to another repository."));
        }
        let dir = repo.git_dir();
        let expected = branch.map(|name| format!("refs/heads/{name}"));
        let actual = crate::refs::head_name(&repo)?;
        if actual.as_ref().map(|head| head.as_bstr())
            != expected.as_ref().map(|name| name.as_bytes().as_bstr())
        {
            return Err(blocked("The checked-out branch changed. Preview again."));
        }
        if let Some(name) = branch {
            if repo.config_snapshot().boolean("core.sparseCheckout") == Some(true) {
                self.held.insert(
                    name.to_owned(),
                    "Open the sparse checkout to update it manually.".into(),
                );
            }
            if dir.join("locked").try_exists()? || dir.join("index.lock").try_exists()? {
                self.held.insert(
                    name.to_owned(),
                    "The worktree or its index is locked.".to_owned(),
                );
            }
            if crate::refs::operation_state(&repo)?.is_some()
                || dir.join("MERGE_HEAD").try_exists()?
                || dir.join("SQUASH_MSG").try_exists()?
            {
                self.reserve(name, path);
            }
        }
        for state in [
            "rebase-merge/head-name",
            "rebase-apply/head-name",
            "BISECT_START",
        ] {
            let marker = dir.join(state);
            if marker.try_exists()? {
                let text = std::fs::read_to_string(marker)?;
                let name = text.trim();
                if let Some(name) = name.strip_prefix("refs/heads/") {
                    self.reserve(name, path);
                } else if state == "BISECT_START" {
                    self.reserve(name, path);
                }
            }
        }
        let updates = dir.join("rebase-merge/update-refs");
        if updates.try_exists()? {
            for name in std::fs::read_to_string(updates)?
                .lines()
                .filter_map(|line| line.strip_prefix("refs/heads/"))
            {
                self.reserve(name, path);
            }
        }
        Ok(())
    }

    pub fn paths(&self, name: &str) -> &[PathBuf] {
        self.paths.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn require_available(&self, handle: &GixRepo, name: &str) -> Result<()> {
        if let Some(reason) = self.held.get(name) {
            return Err(blocked(reason));
        }
        if name == "git-annex"
            || (adjusted_branch(name).is_some() && annex_in_use(&handle.reopen_repo()?))
        {
            return Err(blocked("Use git-annex to update this branch."));
        }
        Ok(())
    }
}

pub(super) fn require_matching_source(
    handle: &GixRepo,
    name: &str,
    worktrees: &[PathBuf],
    expected: Option<&Upstream>,
    remote_stamp: u64,
) -> Result<()> {
    for path in worktrees {
        let repo =
            crate::open::open_worktree_repo_with(path, handle.repo().open_options().permissions)
                .map_err(crate::refs::failure)?;
        if super::configured(&repo, name)?.as_ref() != expected
            || super::Sources::read(&repo)?.stamp != remote_stamp
        {
            return Err(blocked(format!(
                "Worktree {} uses different upstream or remote settings.",
                path.display()
            )));
        }
    }
    Ok(())
}

pub(super) fn require_checkout(handle: &GixRepo, path: &Path, name: &str) -> Result<()> {
    let mut checkouts = Checkouts::default();
    checkouts.inspect(handle, path, Some(name))?;
    checkouts.require_available(handle, name)
}

pub(super) fn tree_command(path: &Path) -> std::process::Command {
    let mut cmd = git_workdir_cmd_for(path);
    cmd.arg("--no-replace-objects");
    push_read_only_diff_flags(&mut cmd);
    cmd
}

fn read_paths(path: &Path, args: &[&str], cancellation: &CancellationToken) -> Result<Vec<u8>> {
    let mut cmd = tree_command(path);
    cmd.args(args);
    run_git_capture_bytes_cancellable(cmd, "check local edits before fast-forward", cancellation)
}

fn paths(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
}

pub(super) fn check_files(
    path: &Path,
    old: &CommitId,
    new: &CommitId,
    cancellation: &CancellationToken,
) -> Result<()> {
    check_overlap(path, old, new, cancellation)?;
    read_tree(path, old, new, true, cancellation)
        .map_err(|error| blocked(format!("Git could not preserve the working files. {error}")))
}

pub(super) fn check_overlap(
    path: &Path,
    old: &CommitId,
    new: &CommitId,
    cancellation: &CancellationToken,
) -> Result<()> {
    let incoming = read_paths(
        path,
        &[
            "diff",
            "--raw",
            "--no-abbrev",
            "-z",
            "--no-ext-diff",
            "--no-renames",
            "--ignore-submodules=none",
            old.as_ref(),
            new.as_ref(),
            "--",
        ],
        cancellation,
    )?;
    let incoming = super::super::comparison::parse_raw_changes(&incoming, cancellation)?;
    for change in &incoming {
        let relative = validated_repo_relative_path(&change.path)?;
        if change.is_submodule {
            let folder = symlink_free_write_target(path, &relative)?;
            if folder.is_dir() && folder.read_dir()?.next().is_some() {
                return Err(blocked(format!(
                    "Open the worktree to update submodule {}.",
                    relative.display()
                )));
            }
        }
        if change.kind == FileStatusKind::Added
            && symlink_free_write_target(path, &relative)?.try_exists()?
        {
            return Err(blocked(format!(
                "Would overwrite local path {}.",
                relative.display()
            )));
        }
    }
    let changed = incoming
        .iter()
        .map(|change| change.path.as_path())
        .collect();
    let flags = read_paths(path, &["ls-files", "-v", "-z"], cancellation)?;
    let staged = read_paths(
        path,
        &[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-ext-diff",
            "--no-renames",
            "--ignore-submodules=none",
            old.as_ref(),
            "--",
        ],
        cancellation,
    )?;
    let unstaged = read_paths(
        path,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-ext-diff",
            "--no-renames",
            "--ignore-submodules=none",
            "--",
        ],
        cancellation,
    )?;
    let special = paths(&flags)
        .filter(|entry| !entry.starts_with(b"H "))
        .filter_map(|entry| entry.get(2..));
    let local = paths(&staged)
        .chain(paths(&unstaged))
        .chain(special)
        .map(|name| path_buf_from_git_bytes(name, "local path"))
        .collect::<Result<FxHashSet<_>>>()?;
    if let Some(file) = overlapping_index_path(&changed, &local) {
        return Err(blocked(format!(
            "Local changes overlap {}.",
            file.display()
        )));
    }
    Ok(())
}

pub(super) fn read_tree(
    path: &Path,
    old: &CommitId,
    new: &CommitId,
    dry: bool,
    cancellation: &CancellationToken,
) -> Result<()> {
    let mut command = tree_command(path);
    command.args(["read-tree", "--no-recurse-submodules", "-u", "-m"]);
    if dry {
        command.arg("--dry-run");
    }
    command.args([old.as_ref(), new.as_ref()]);
    run_git_capture_bytes_cancellable(command, "git read-tree (fast-forward)", cancellation)?;
    Ok(())
}
