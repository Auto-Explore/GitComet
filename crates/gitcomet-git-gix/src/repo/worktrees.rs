use super::GixRepo;
use crate::util::{
    git_index_write_cmd_for, path_buf_from_git_bytes, run_git_capture_bytes_cancellable,
    run_git_with_output, validate_ref_like_arg,
};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{
    CancellationToken, CommandOutput, GitBackend, GitRepository, Result, WorktreeCheckout,
};
use gix::bstr::ByteSlice as _;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::SystemTime;

mod native_config;
#[cfg(test)]
mod native_config_tests;

impl GixRepo {
    pub(super) fn list_worktrees_impl(&self) -> Result<Vec<Worktree>> {
        self.list_worktrees_cancellable_impl(&CancellationToken::new())
    }

    pub(super) fn list_worktrees_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Worktree>> {
        cancellation.check_cancelled()?;
        // The existing layout can only reject the optimization. In particular,
        // linked checkouts should not reparse configuration before invoking Git.
        // A positive still refreshes refs/config and rechecks the whole layout;
        // registrations and configuration can change while this handle is open.
        if !worktree_environment_overridden()
            && self.may_be_sole_primary_worktree()
            && let Some(repo) = native_config::reopen(self)
        {
            cancellation.check_cancelled()?;
            if let Some(worktree) = sole_primary_worktree(&repo) {
                cancellation.check_cancelled()?;
                let mut worktrees = vec![worktree];
                fill_last_activity(&repo, &mut worktrees);
                return Ok(worktrees);
            }
        }
        cancellation.check_cancelled()?;
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("worktree").arg("list").arg("--porcelain").arg("-z");
        let output = run_git_capture_bytes_cancellable(
            cmd,
            "git worktree list --porcelain -z",
            cancellation,
        )?;
        let mut worktrees = parse_git_worktree_list_porcelain_z(&output)?;
        cancellation.check_cancelled()?;
        let repo = self.repo();
        if let Some(primary) = worktrees.first_mut()
            && let Some(checkout) = configured_primary_checkout(&repo, primary)
        {
            primary.path = checkout;
        }
        fill_last_activity(&repo, &mut worktrees);
        Ok(worktrees)
    }

    /// A stale negative only forgoes the native path; a positive is not evidence
    /// that a listing can be returned without the fresh authoritative checks.
    fn may_be_sole_primary_worktree(&self) -> bool {
        let common_dir = {
            let store = self.store.read().expect("repo store");
            let git_dir = store.repo.git_dir();
            let common_dir = store.repo.common_dir.as_deref().unwrap_or(git_dir);
            if git_dir != common_dir {
                return false;
            }
            common_dir.to_path_buf()
        };
        // The store guard must not outlive the path read: filesystem I/O and
        // the subsequent fresh open must not delay a store replacement.
        no_worktree_registrations(&common_dir)
    }

    pub(super) fn add_worktree_with_output_impl(
        &self,
        path: &Path,
        checkout: &WorktreeCheckout,
    ) -> Result<CommandOutput> {
        let mut cmd = self.git_index_write_cmd();
        let label = match checkout {
            WorktreeCheckout::Existing { reference } => {
                push_worktree_args(&mut cmd, &["add"], path, Some(reference))?
            }
            WorktreeCheckout::NewBranch { name, start } => {
                validate_ref_like_arg(name, "worktree branch")?;
                push_worktree_args(
                    &mut cmd,
                    &["add", "--no-track", "-b", name],
                    path,
                    start.as_deref(),
                )?
            }
            WorktreeCheckout::TrackRemote { name, upstream } => {
                validate_ref_like_arg(name, "worktree branch")?;
                validate_ref_like_arg(&upstream.remote, "remote name")?;
                validate_ref_like_arg(&upstream.branch, "branch name")?;
                let tracking_ref = self.live_tracking_ref(upstream, "git worktree add --track")?;
                push_worktree_args(
                    &mut cmd,
                    &["add", "--track", "-b", name],
                    path,
                    Some(&tracking_ref),
                )?
            }
        };
        run_git_with_output(cmd, &label)
    }

    pub(super) fn remove_worktree_with_output_impl(&self, path: &Path) -> Result<CommandOutput> {
        let mut cmd = self.git_workdir_cmd();
        // The refusals `--force` overrides are recognized by Git's English text.
        cmd.env("LC_ALL", "C");
        let label = push_worktree_args(&mut cmd, &["remove"], path, None)?;
        self.remove_or_unregister_worktree(cmd, &label, path)
    }

    pub(super) fn force_remove_worktree_with_output_impl(
        &self,
        path: &Path,
    ) -> Result<CommandOutput> {
        let mut cmd = self.git_workdir_cmd();
        let label = push_worktree_args(&mut cmd, &["remove", "--force"], path, None)?;
        self.remove_or_unregister_worktree(cmd, &label, path)
    }

    pub(super) fn unregister_missing_worktree_impl(&self, path: &Path) -> Result<CommandOutput> {
        let wanted = self.spec.workdir.join(path);
        self.remove_stale_registration(&wanted).ok_or_else(|| {
            Error::new(ErrorKind::Backend(format!(
                "The worktree at '{}' can no longer be unregistered. Refresh its status.",
                wanted.display()
            )))
        })?;
        Ok(CommandOutput {
            command: "Unregister missing worktree".to_string(),
            stdout: format!(
                "Removed the stale worktree registration for {}.\n",
                wanted.display()
            ),
            stderr: String::new(),
            exit_code: Some(0),
        })
    }

    pub(super) fn lock_worktree_with_output_impl(
        &self,
        path: &Path,
        reason: Option<&str>,
    ) -> Result<CommandOutput> {
        let mut cmd = self.git_workdir_cmd();
        let reason = reason.map(str::trim).filter(|reason| !reason.is_empty());
        let args: &[&str] = match reason {
            Some(reason) => &["lock", "--reason", reason],
            None => &["lock"],
        };
        let label = push_worktree_args(&mut cmd, args, path, None)?;
        run_git_with_output(cmd, &label)
    }

    pub(super) fn unlock_worktree_with_output_impl(&self, path: &Path) -> Result<CommandOutput> {
        let mut cmd = self.git_workdir_cmd();
        let label = push_worktree_args(&mut cmd, &["unlock"], path, None)?;
        run_git_with_output(cmd, &label)
    }

    pub(super) fn detach_worktree_head_impl(&self, path: &Path) -> Result<CommandOutput> {
        let mut cmd = git_index_write_cmd_for(path);
        cmd.arg("checkout").arg("--detach");
        run_git_with_output(cmd, "git checkout --detach")
    }

    /// Opened through the backend, so a handle already open for the worktree
    /// is shared.
    pub(super) fn open_worktree_impl(&self, path: &Path) -> Result<Arc<dyn GitRepository>> {
        crate::GixBackend.open(path)
    }

    fn remove_or_unregister_worktree(
        &self,
        cmd: Command,
        label: &str,
        path: &Path,
    ) -> Result<CommandOutput> {
        run_git_with_output(cmd, label).or_else(|error| {
            // Only a removal Git ran and refused: a Git that could not start
            // or timed out has not said the worktree is beyond removing.
            matches!(error.kind(), ErrorKind::Git(_))
                .then(|| self.unregister_stale_worktree(path, label))
                .flatten()
                .ok_or(error)
        })
    }

    fn remove_stale_registration(&self, wanted: &Path) -> Option<()> {
        let repo = self.repo();
        let proxy = repo.worktrees().ok()?.into_iter().find(|proxy| {
            proxy
                .base()
                .is_ok_and(|base| canonicalize_or_original(base) == wanted)
        })?;
        if !proxy.is_prunable()
            || !matches!(std::fs::symlink_metadata(wanted.join(".git")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            return None;
        }
        let admin_dir = proxy.git_dir();
        std::fs::remove_dir_all(admin_dir).ok()?;
        if let Some(registrations) = admin_dir.parent() {
            let _ = std::fs::remove_dir(registrations);
        }
        Some(())
    }

    /// Git lists a worktree as prunable once its `.git` link is gone, but
    /// `git worktree remove` only accepts that when the whole directory is
    /// gone too: a directory that outlived its link (a temp cleaner deletes
    /// files and keeps folders) fails validation, with or without `--force`.
    ///
    /// Drop that one registration the way `git worktree prune` would. Prune
    /// itself would also clear every other stale worktree, such as one on an
    /// unplugged drive, which nobody asked for. The directory goes too when
    /// only empty folders are left of it; anything else stays, since without
    /// the link Git cannot tell whether it holds changes.
    fn unregister_stale_worktree(&self, path: &Path, label: &str) -> Option<CommandOutput> {
        let wanted = canonicalize_or_original(self.spec.workdir.join(path));
        self.remove_stale_registration(&wanted)?;
        let directory = if remove_directory_husk(&wanted) {
            "Only empty folders were left of its directory, so it was deleted too."
        } else {
            "Its directory was left in place: it lost its .git file, so Git cannot tell \
             whether what remains holds changes."
        };
        Some(CommandOutput {
            command: label.to_string(),
            stdout: format!(
                "Removed the stale worktree registration for {path}.\n{directory}\n",
                path = wanted.display()
            ),
            stderr: String::new(),
            exit_code: Some(0),
        })
    }
}

/// Delete `root` when nothing but empty directories is left under it, and
/// report whether it is gone. A file, a symlink or an unreadable entry
/// anywhere keeps the whole tree.
fn remove_directory_husk(root: &Path) -> bool {
    // Parents come before their children, so removal walks the list backwards.
    let mut directories = vec![root.to_path_buf()];
    let mut scanned = 0;
    while scanned < directories.len() {
        let directory = directories[scanned].clone();
        scanned += 1;
        if !std::fs::symlink_metadata(&directory).is_ok_and(|metadata| plain_directory(&metadata)) {
            return false;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            directories.push(entry.path());
        }
    }
    // `remove_dir` refuses a directory that gained an entry since the scan.
    directories
        .iter()
        .rev()
        .all(|directory| std::fs::remove_dir(directory).is_ok())
}

fn configured_primary_checkout(
    repo: &gix::Repository,
    primary: &Worktree,
) -> Option<std::path::PathBuf> {
    let configured = repo
        .config_snapshot()
        .plumbing()
        .string_filter("core.worktree", |meta| {
            meta.source == gix::config::Source::Local && meta.level == 0
        })?;
    if primary.bare
        || configured.is_empty()
        || !same_file::is_same_file(&primary.path, repo.common_dir()).ok()?
    {
        return None;
    }
    let checkout = primary
        .path
        .join(path_buf_from_git_bytes(&configured, "core.worktree").ok()?);
    let git_dir = gix::discover::path::from_gitdir_file(&checkout.join(".git")).ok()?;
    same_file::is_same_file(git_dir, &primary.path)
        .ok()?
        .then(|| canonicalize_or_original(checkout))
}

fn worktree_environment_overridden() -> bool {
    [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
}

fn no_worktree_registrations(common_dir: &Path) -> bool {
    let registrations = common_dir.join("worktrees");
    match std::fs::symlink_metadata(&registrations) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Ok(metadata) if plain_directory(&metadata) => {
            // An entry or a failed enumeration may represent another checkout.
            std::fs::read_dir(&registrations).is_ok_and(|mut entries| entries.next().is_none())
        }
        _ => false,
    }
}

/// Only the conventional primary checkout with a resolved HEAD is handled
/// here. Git remains authoritative for linked, bare and unusual layouts.
fn sole_primary_worktree(repo: &gix::Repository) -> Option<Worktree> {
    if repo.git_dir_trust() != gix::sec::Trust::Full
        || repo.is_bare()
        || repo.git_dir() != repo.common_dir()
        || crate::refs::backend(repo).ok()? != crate::refs::RefBackend::Files
        || repo.config_snapshot().string("core.worktree").is_some()
    {
        return None;
    }
    let workdir = repo.workdir()?;
    let dot_git = workdir.join(".git");
    if !plain_directory(&std::fs::symlink_metadata(workdir).ok()?)
        || !plain_directory(&std::fs::symlink_metadata(&dot_git).ok()?)
        || !same_file::is_same_file(repo.git_dir(), &dot_git).ok()?
    {
        return None;
    }

    if !no_worktree_registrations(repo.common_dir()) {
        return None;
    }

    let refs = crate::refs::view(repo).ok()?;
    let (id, branch, detached) = match refs.find_exact(b"HEAD").ok()??.target {
        gix::refs::Target::Symbolic(name) => {
            let branch = name.as_bstr().strip_prefix(b"refs/heads/")?;
            // Symbolic chains and unborn refs retain Git's existing behavior.
            let gix::refs::Target::Object(id) = refs.find_exact(name.as_bstr()).ok()??.target
            else {
                return None;
            };
            (id, Some(branch.to_str_lossy().into_owned()), false)
        }
        gix::refs::Target::Object(id) => (id, None, true),
    };
    // Like Git's porcelain listing, return the ref's OID without loading its
    // object. Missing objects and detached tag targets still have a worktree row.
    let mut worktree = Worktree {
        path: workdir.to_path_buf(),
        bare: false,
        head: Some(CommitId(super::oid_to_arc_str(&id))),
        branch,
        detached,
        last_activity: None,
        // The primary worktree is the directory this repository was opened in.
        missing: false,
        locked: None,
    };
    canonicalize_worktree_path(&mut worktree);
    Some(worktree)
}

fn plain_directory(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // Junctions and other reparse points are not all exposed as symlinks.
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    metadata.is_dir() && !metadata.file_type().is_symlink()
}

/// Append `git worktree <args> -- <path> [<reference>]` and return the display
/// label.
///
/// `path` and `reference` are typed by the user, so `--` keeps a value that
/// starts with `-` out of the option parser, and the reference is checked the
/// way every other ref argument in this crate is.
fn push_worktree_args(
    cmd: &mut Command,
    args: &[&str],
    path: &Path,
    reference: Option<&str>,
) -> Result<String> {
    if let Some(reference) = reference {
        validate_ref_like_arg(reference, "worktree reference")?;
    }
    // The label is a human-readable summary, so `--` stays an argv concern only.
    cmd.arg("worktree").args(args).arg("--").arg(path);
    let mut label = format!("git worktree {} {}", args.join(" "), path.display());
    if let Some(reference) = reference {
        cmd.arg(reference);
        label.push(' ');
        label.push_str(reference);
    }
    Ok(label)
}

pub(super) fn parse_git_worktree_list_porcelain_z(output: &[u8]) -> Result<Vec<Worktree>> {
    let mut out = Vec::new();
    let mut current: Option<Worktree> = None;

    for field in output.split(|b| *b == b'\0') {
        if field.is_empty() {
            if let Some(mut wt) = current.take() {
                canonicalize_worktree_path(&mut wt);
                out.push(wt);
            }
            continue;
        }

        if let Some(rest) = field.strip_prefix(b"worktree ") {
            if let Some(mut wt) = current.take() {
                canonicalize_worktree_path(&mut wt);
                out.push(wt);
            }
            current = Some(Worktree {
                path: path_buf_from_git_bytes(rest, "git worktree list path")?,
                bare: false,
                head: None,
                branch: None,
                detached: false,
                last_activity: None,
                missing: false,
                locked: None,
            });
            continue;
        }

        let Some(wt) = current.as_mut() else {
            continue;
        };

        if let Some(rest) = field.strip_prefix(b"HEAD ") {
            if !rest.is_empty() {
                wt.head = Some(CommitId(String::from_utf8_lossy(rest).into_owned().into()));
            }
        } else if let Some(rest) = field.strip_prefix(b"branch ") {
            let branch = String::from_utf8_lossy(rest);
            if let Some(stripped) = branch.strip_prefix("refs/heads/") {
                wt.branch = Some(stripped.to_string());
            } else if !branch.is_empty() {
                wt.branch = Some(branch.into_owned());
            }
        } else if field == b"bare" {
            wt.bare = true;
        } else if field == b"prunable" || field.starts_with(b"prunable ") {
            // Git marks a registration whose directory no longer exists.
            wt.missing = true;
        } else if field == b"detached" {
            wt.detached = true;
            wt.branch = None;
        } else if field == b"locked" {
            wt.locked = Some(String::new());
        } else if let Some(reason) = field.strip_prefix(b"locked ") {
            wt.locked = Some(String::from_utf8_lossy(reason).into_owned());
        }
    }

    if let Some(mut wt) = current.take() {
        canonicalize_worktree_path(&mut wt);
        out.push(wt);
    }

    Ok(out)
}

/// Best effort: a worktree whose admin dir cannot be read keeps `None`.
fn fill_last_activity(repo: &gix::Repository, worktrees: &mut [Worktree]) {
    let Ok(refs) = crate::refs::view(repo) else {
        return;
    };
    let linked = repo
        .worktrees()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|proxy| {
            let path = canonicalize_or_original(proxy.base().ok()?);
            let head = format!("worktrees/{}/HEAD", proxy.id().ok()?);
            Some((path, (proxy.git_dir().to_path_buf(), head)))
        })
        .collect::<rustc_hash::FxHashMap<_, _>>();
    for (ix, worktree) in worktrees.iter_mut().enumerate() {
        let (admin_dir, head) = match linked.get(&worktree.path) {
            Some((admin_dir, head)) => (admin_dir.as_path(), head.as_str()),
            // Git lists the main worktree first.
            None if ix == 0 && !worktree.bare => (repo.common_dir(), "main-worktree/HEAD"),
            None => continue,
        };
        worktree.last_activity = last_activity(&refs, admin_dir, head);
    }
}

/// Reflog file mtimes are useless here: `git gc` rewrites every worktree's
/// reflog at once, so the newest entry's own time is read instead.
fn last_activity(
    refs: &crate::refs::RefsView<'_>,
    admin_dir: &Path,
    head: &str,
) -> Option<SystemTime> {
    let index_written = std::fs::metadata(admin_dir.join("index"))
        .and_then(|metadata| metadata.modified())
        .ok();
    let head_moved = refs
        .reflog(head, Some(1))
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .and_then(|line| u64::try_from(line.signature.time.seconds).ok())
        .and_then(|secs| SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(secs)));
    index_written.max(head_moved)
}

fn canonicalize_worktree_path(worktree: &mut Worktree) {
    worktree.path = canonicalize_or_original(worktree.path.clone());
}

/// Nothing is at `path`, or an empty directory.
pub(super) fn worktree_path_available(path: &Path) -> Result<bool> {
    match std::fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => Ok(false),
        Err(error) => {
            Err(Error::from(error).with_context("read the new worktree's folder", Some(path)))
        }
    }
}

#[cfg(test)]
mod tests;
