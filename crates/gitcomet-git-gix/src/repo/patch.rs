use super::GixRepo;
use crate::util::{run_git_with_output, run_git_with_stdin_to_file};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, CommandOutput, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use tempfile::NamedTempFile;

/// `patch` in a temp file for `git apply`, which reads it by path.
pub(super) fn write_patch_file(patch: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new()
        .map_err(|error| Error::from(error).with_context("create temporary Git input", None))?;
    file.write_all(patch).map_err(|error| {
        Error::from(error).with_context("write temporary Git input", Some(file.path()))
    })?;
    Ok(file)
}

/// NUL-terminated paths for `--pathspec-from-file` with `--pathspec-file-nul`;
/// a long path list would overflow a Windows command line.
pub(super) fn write_pathspec_file<'a>(
    paths: impl IntoIterator<Item = &'a [u8]>,
) -> Result<NamedTempFile> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(path);
        bytes.push(0);
    }
    write_patch_file(&bytes)
}

pub(super) fn write_replacing_destination(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = destination_staging_file(dest)?;
    file.write_all(bytes)?;
    gitcomet_core::fs_utils::persist_replacing_file(file, dest)
}

/// Stage beside the destination so persisting the file replaces a symlink
/// at that path without writing through it to its target.
fn destination_staging_file(dest: &Path) -> std::io::Result<NamedTempFile> {
    let dir = dest
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(gitcomet_core::path_utils::SAVE_STAGING_PREFIX);
    // Created like `fs::write` would: 0o666 less the umask, not 0o600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(dir)
}

fn patch_commit<'repo>(
    repo: &'repo gix::Repository,
    shallow: &super::ShallowSnapshot,
    id: &CommitId,
) -> Result<gix::Commit<'repo>> {
    let commit = super::log::find_commit_by_id(repo, id)?;
    let first = {
        let mut parents = commit.parent_ids();
        let first = parents.next();
        if parents.next().is_some() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Cannot export merge commit {id} as a patch"
            ))));
        }
        first
    };
    let tree = |commit: &gix::Commit<'_>| {
        commit.tree_id().map(|tree| tree.detach()).map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "Cannot read tree for {id}: {error}"
            )))
        })
    };
    let base = if let Some(parent) = first {
        if shallow.0.binary_search(&commit.id).is_ok() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Fetch the parent of shallow commit {id} before exporting its patch"
            ))));
        }
        let parent = repo.find_commit(parent.detach()).map_err(|error| {
            Error::new(ErrorKind::Backend(format!(
                "Cannot read parent of {id}: {error}"
            )))
        })?;
        tree(&parent)?
    } else {
        gix::ObjectId::empty_tree(repo.object_hash())
    };
    if tree(&commit)? == base {
        return Err(Error::new(ErrorKind::Backend(format!(
            "Cannot export empty commit {id} as a patch"
        ))));
    }
    Ok(commit)
}

fn check_patch_series(
    file: &NamedTempFile,
    ids: &[CommitId],
    cancellation: &CancellationToken,
) -> Result<()> {
    let mut reader = BufReader::new(file.reopen()?);
    let mut line = Vec::new();
    let mut expected = ids.iter();
    while (&mut reader).take(128).read_until(b'\n', &mut line)? != 0 {
        cancellation.check_cancelled()?;
        if !line.ends_with(b"\n") {
            reader.skip_until(b'\n')?;
        } else if let Some(sha) = line
            .trim_ascii_end()
            .strip_prefix(b"From ")
            .and_then(|line| line.strip_suffix(b" Mon Sep 17 00:00:00 2001"))
            && expected.next().map(|id| id.as_ref().as_bytes()) != Some(sha)
        {
            return Err(Error::new(ErrorKind::Backend(
                "Git exported an unexpected patch series".into(),
            )));
        }
        line.clear();
    }
    if expected.next().is_some() {
        return Err(Error::new(ErrorKind::Backend(
            "Git did not export every selected commit".into(),
        )));
    }
    Ok(())
}

impl GixRepo {
    pub(super) fn export_patch_with_output_impl(
        &self,
        commit_ids: &[CommitId],
        dest: &Path,
    ) -> Result<CommandOutput> {
        let repo = self.repo();
        let shallow = super::log::shallow_snapshot(&repo)?;
        let mut order = super::log::ReplayOrder::new(&shallow);
        let cancellation = order.cancellation.clone();
        for id in commit_ids {
            cancellation.check_cancelled()?;
            let commit = patch_commit(&repo, &shallow, id)?;
            order.select(CommitId(super::oid_to_arc_str(&commit.id)), &commit)?;
        }
        let ids = order.finish(&repo)?;
        let command = match ids.as_slice() {
            [] => {
                return Err(Error::new(ErrorKind::Backend(
                    "Select at least one commit to export".into(),
                )));
            }
            [id] => format!("Export patch {id}"),
            many => format!("Export {} commits as patches", many.len()),
        };
        let mut input = Vec::new();
        for id in ids.iter().rev() {
            cancellation.check_cancelled()?;
            input.extend_from_slice(id.as_ref().as_bytes());
            input.push(b'\n');
        }
        let mut cmd = self.git_workdir_cmd();
        cmd.args([
            "format-patch",
            "--stdout",
            "--binary",
            "--ignore-submodules=none",
            "--submodule=short",
            "--no-walk=unsorted",
            "--stdin",
            "--root",
            "--no-cover-letter",
            "--no-base",
            "--no-zero-commit",
        ]);
        let io_error = |error| Error::from(error).with_context("export patch", Some(dest));
        let file = destination_staging_file(dest).map_err(io_error)?;
        let output = file.as_file().try_clone().map_err(io_error)?;
        let input = write_patch_file(&input)?;
        run_git_with_stdin_to_file(cmd, input.reopen()?, output, "git format-patch --stdout")?;
        check_patch_series(&file, &ids, &cancellation)?;
        cancellation.check_cancelled()?;
        file.persist(dest).map_err(|error| io_error(error.error))?;
        Ok(CommandOutput {
            command,
            stdout: format!("Saved patch to {}", dest.display()),
            stderr: String::new(),
            exit_code: Some(0),
        })
    }

    pub(super) fn apply_patch_with_output_impl(&self, patch: &Path) -> Result<CommandOutput> {
        let mut cmd = self.git_index_write_cmd();
        cmd.arg("am").arg("--3way").arg("--").arg(patch);
        run_git_with_output(cmd, &format!("git am --3way {}", patch.display()))
    }

    pub(super) fn apply_unified_patch_to_index_with_output_impl(
        &self,
        patch: &[u8],
        reverse: bool,
    ) -> Result<CommandOutput> {
        let tmp_file = write_patch_file(patch)?;
        let tmp_path = tmp_file.path();

        let mut cmd = self.git_index_write_cmd();
        cmd.arg("apply")
            .arg("--cached")
            .arg("--recount")
            .arg("--whitespace=nowarn");
        if reverse {
            cmd.arg("--reverse");
        }
        cmd.arg(tmp_path);

        let label = if reverse {
            format!("git apply --cached --reverse {}", tmp_path.display())
        } else {
            format!("git apply --cached {}", tmp_path.display())
        };

        run_git_with_output(cmd, &label)
    }

    pub(super) fn apply_unified_patch_to_worktree_with_output_impl(
        &self,
        patch: &[u8],
        reverse: bool,
    ) -> Result<CommandOutput> {
        let tmp_file = write_patch_file(patch)?;
        let tmp_path = tmp_file.path();

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("apply").arg("--recount").arg("--whitespace=nowarn");
        if reverse {
            cmd.arg("--reverse");
        }
        cmd.arg(tmp_path);

        let label = if reverse {
            format!("git apply --reverse {}", tmp_path.display())
        } else {
            format!("git apply {}", tmp_path.display())
        };

        run_git_with_output(cmd, &label)
    }
}
