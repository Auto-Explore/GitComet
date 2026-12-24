use super::GixRepo;
use crate::refs::failure;
use crate::repo::branch_ops::direct_tip;
use crate::repo::object_id_from_commit_id;
use crate::repo::status::is_plain_directory;
use crate::util::{
    disable_fsmonitor, git_command_timeout, git_workdir_cmd_for,
    run_git_parsed_stdout_maybe_cancellable,
};
use gitcomet_core::branch_cleanup::CleanupBlocker;
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::WorktreeRemovalBlocker;
use gitcomet_core::filesystem::same_volume;
use gitcomet_core::path_utils::strip_windows_verbatim_prefix;
use gitcomet_core::services::{CancellationToken, Result};
use gix::index::entry::{Flags, Mode};
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};

const CHANGES: CleanupBlocker = CleanupBlocker::Removal(WorktreeRemovalBlocker::Changes);

fn canonical(path: &Path) -> Result<PathBuf> {
    Ok(strip_windows_verbatim_prefix(fs::canonicalize(path)?))
}

fn removable_directory(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if !is_plain_directory(path) || !same_volume(path, parent) {
        return false;
    }
    #[cfg(unix)]
    {
        use rustix::fs::{Access, access};
        let mode = Access::WRITE_OK | Access::EXEC_OK;
        if access(path, mode).is_err() || access(parent, mode).is_err() {
            return false;
        }
    }
    true
}

pub(super) fn check_registrations(repo: &gix::Repository) -> Result<()> {
    let dir = repo.common_dir().join("worktrees");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let private = entry?.path();
        if !is_plain_directory(&private) || !crate::refs::is_worktree_registration(&private) {
            return Err(failure(format!(
                "Cannot verify the worktree registration at {}. Repair it before cleanup.",
                private.display()
            )));
        }
    }
    Ok(())
}

fn registration(
    owner: &gix::Repository,
    linked: &gix::Repository,
    path: &Path,
) -> Result<Option<CleanupBlocker>> {
    let common = canonical(owner.common_dir())?;
    let private = canonical(linked.git_dir())?;
    if !removable_directory(path)
        || !removable_directory(&private)
        || canonical(path)? != path
        || !fs::symlink_metadata(path.join(".git"))?.is_file()
        || linked.workdir().map(canonical).transpose()?.as_deref() != Some(path)
        || private.parent() != Some(common.join("worktrees").as_path())
        || common.starts_with(path)
        || path.starts_with(&common)
    {
        return Ok(Some(CleanupBlocker::Unreadable));
    }
    if let Some(main) = owner.workdir()
        && canonical(main)?.starts_with(path)
    {
        return Ok(Some(CleanupBlocker::Overlap));
    }
    let mut matched = false;
    for proxy in owner.worktrees().map_err(failure)? {
        let base = proxy.base().map_err(failure)?;
        let other = canonical(&base)?;
        if other == path {
            if matched || !is_plain_directory(&base) || canonical(proxy.git_dir())? != private {
                return Ok(Some(CleanupBlocker::Overlap));
            }
            if proxy.is_locked() || private.join("locked").try_exists()? {
                return Ok(Some(CleanupBlocker::Locked));
            }
            matched = true;
        } else if other.starts_with(path) || path.starts_with(other) {
            return Ok(Some(CleanupBlocker::Overlap));
        }
    }
    Ok((!matched).then_some(CleanupBlocker::Unreadable))
}

fn has_private_data(dir: &Path, refs: &crate::refs::RefsView<'_>, message: &[u8]) -> Result<bool> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let kind = item.file_type()?;
        if kind.is_file() {
            match name.to_str() {
                Some("HEAD" | "ORIG_HEAD" | "commondir" | "gitdir" | "index") => {}
                Some("COMMIT_EDITMSG")
                    if item.metadata()?.len() == message.len() as u64
                        && fs::read(item.path())? == message => {}
                _ => return Ok(true),
            }
            continue;
        }
        if !kind.is_dir()
            || !matches!(name.to_str(), Some("refs" | "logs" | "reftable"))
            || !removable_directory(&item.path())
        {
            return Ok(true);
        }
        for file in fs::read_dir(item.path())? {
            let file = file?;
            if !file.file_type()?.is_file() || !refs.is_worktree_metadata(&name, &file.file_name())
            {
                return Ok(true);
            }
        }
    }
    refs.has_worktree_refs()
}

fn blob_id(hash: gix::hash::Kind, stream: &mut dyn Read, len: u64) -> Result<gix::ObjectId> {
    gix::objs::compute_stream_hash(
        hash,
        gix::objs::Kind::Blob,
        stream,
        len,
        &mut gix::progress::Discard,
        &Default::default(),
    )
    .map_err(failure)
}

fn matches_blob(path: &Path, entry: &gix::index::Entry) -> Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    let hash = entry.id.kind();
    let kind = gix::objs::Kind::Blob;
    if meta.is_symlink() && entry.mode == Mode::SYMLINK {
        let link = fs::read_link(path)?;
        return Ok(
            gix::objs::compute_hash(hash, kind, link.as_os_str().as_encoded_bytes())
                .map_err(failure)?
                == entry.id,
        );
    }
    if !meta.is_file() || !matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE) {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if (meta.permissions().mode() & 0o100 != 0) != (entry.mode == Mode::FILE_EXECUTABLE) {
            return Ok(false);
        }
    }
    let mut file = fs::File::open(path)?;
    let id = blob_id(hash, &mut file, meta.len())?;
    let after = file.metadata()?;
    Ok(id == entry.id && meta.len() == after.len() && meta.modified()? == after.modified()?)
}

fn uses_filter(
    path: &Path,
    index: &gix::index::State,
    cancellation: &CancellationToken,
) -> Result<bool> {
    let mut paths = BufWriter::new(tempfile::tempfile()?);
    for entry in index.entries() {
        cancellation.check_cancelled()?;
        paths.write_all(entry.path(index))?;
        paths.write_all(&[0])?;
    }
    paths.rewind()?;
    let mut cmd = git_workdir_cmd_for(path);
    disable_fsmonitor(&mut cmd);
    cmd.env("GIT_NO_LAZY_FETCH", "1").args([
        "--no-optional-locks",
        "check-attr",
        "--stdin",
        "--all",
        "-z",
    ]);
    run_git_parsed_stdout_maybe_cancellable(
        cmd,
        "git check-attr",
        false,
        Some(paths.into_inner().map_err(failure)?),
        Some(cancellation),
        git_command_timeout(),
        |stdout| {
            let mut fields = BufReader::new(stdout).split(0);
            let mut filtered = false;
            while let Some(path) = fields.next() {
                path?;
                let incomplete = || failure("Incomplete git check-attr output");
                let name = fields.next().transpose()?.ok_or_else(incomplete)?;
                fields.next().transpose()?.ok_or_else(incomplete)?;
                filtered |= name == b"filter";
            }
            Ok(filtered)
        },
    )
}

fn check_files(
    root: &Path,
    index: &gix::index::State,
    cancellation: &CancellationToken,
) -> Result<Option<CleanupBlocker>> {
    let mut folders = vec![root.to_owned()];
    let mut present = 0;
    while let Some(dir) = folders.pop() {
        cancellation.check_cancelled()?;
        if !removable_directory(&dir) {
            return Ok(Some(CleanupBlocker::Unreadable));
        }
        for item in fs::read_dir(&dir)? {
            cancellation.check_cancelled()?;
            let item = item?;
            let path = item.path();
            let relative = path.strip_prefix(root).map_err(failure)?;
            if relative == Path::new(".git") {
                continue;
            }
            let key = gix::path::to_unix_separators_on_windows(
                gix::path::into_bstr(relative).map_err(failure)?,
            );
            let entry = index.entry_by_path(key.as_ref());
            if item.file_type()?.is_dir() {
                if entry.is_some_and(|entry| entry.mode == Mode::COMMIT) {
                    if !removable_directory(&path) || fs::read_dir(&path)?.next().is_some() {
                        return Ok(Some(CleanupBlocker::Removal(
                            WorktreeRemovalBlocker::Submodules,
                        )));
                    }
                    continue;
                }
                let mut prefix = key.to_vec();
                prefix.push(b'/');
                if index.prefixed_entries(prefix.as_slice().into()).is_none() {
                    return Ok(Some(CleanupBlocker::ExtraFiles));
                }
                folders.push(path);
                continue;
            }
            let Some(entry) = entry else {
                return Ok(Some(CleanupBlocker::ExtraFiles));
            };
            if !matches_blob(&path, entry)? {
                return Ok(Some(CHANGES));
            }
            if !entry.flags.contains(Flags::SKIP_WORKTREE) {
                present += 1;
            }
        }
    }
    let expected = index
        .entries()
        .iter()
        .filter(|entry| entry.mode != Mode::COMMIT && !entry.flags.contains(Flags::SKIP_WORKTREE))
        .count();
    Ok((present != expected).then_some(CHANGES))
}

impl GixRepo {
    fn verify_stored_blobs(
        &self,
        index: &gix::index::State,
        cancellation: &CancellationToken,
    ) -> Result<()> {
        let mut input = BufWriter::new(tempfile::tempfile()?);
        let mut blobs = Vec::new();
        for entry in index.entries() {
            if entry.mode != Mode::COMMIT {
                cancellation.check_cancelled()?;
                writeln!(input, "{}", entry.id)?;
                blobs.push(entry.id);
            }
        }
        input.rewind()?;
        let mut cmd = self.cleanup_refs_command();
        cmd.args(["cat-file", "--batch"]);
        run_git_parsed_stdout_maybe_cancellable(
            cmd,
            "git cat-file --batch",
            false,
            Some(input.into_inner().map_err(failure)?),
            Some(cancellation),
            git_command_timeout(),
            move |stdout| {
                let mut reader = BufReader::new(stdout);
                let mut header = String::new();
                for id in blobs {
                    header.clear();
                    reader.read_line(&mut header)?;
                    let invalid = || failure(format!("Could not verify the stored file {id}"));
                    let len = header
                        .strip_prefix(&format!("{id} blob "))
                        .and_then(|size| size.trim_end().parse::<u64>().ok())
                        .ok_or_else(invalid)?;
                    let stored = blob_id(id.kind(), &mut reader, len)?;
                    let mut end = [0];
                    reader.read_exact(&mut end)?;
                    if stored != id || end != *b"\n" {
                        return Err(invalid());
                    }
                }
                Ok(())
            },
        )
    }

    pub(in crate::repo) fn check_cleanup_worktree_impl(
        &self,
        branch: &str,
        tip: &CommitId,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<Option<CleanupBlocker>> {
        cancellation.check_cancelled()?;
        let repo = self.reopen_repo()?;
        let owner = repo.main_repo().map_err(failure)?;
        let Some((held, mut linked)) = self.unique_branch_holder(&repo, branch)? else {
            return Ok(Some(CleanupBlocker::Missing));
        };
        if held != path || self.is_own_workdir(path) {
            return Ok(Some(CleanupBlocker::Unreadable));
        }
        if let Some(blocker) = registration(&owner, &linked, path)? {
            return Ok(Some(blocker));
        }
        linked.objects.ignore_replacements = true;
        let local = format!("refs/heads/{branch}");
        let refs = crate::refs::view(&linked)?;
        if !matches!(refs.head_referents()?.as_slice(), [name] if name.as_bstr() == local.as_bytes())
            || direct_tip(&refs, &local)?.as_ref() != Some(tip)
        {
            return Ok(Some(CleanupBlocker::Unreadable));
        }
        if crate::refs::operation_state(&linked)?.is_some()
            || linked.git_dir().join("index.lock").try_exists()?
            || linked.git_dir().join("HEAD.lock").try_exists()?
            || linked.git_dir().join("config.worktree.lock").try_exists()?
        {
            return Ok(Some(CleanupBlocker::Operation));
        }
        let id = object_id_from_commit_id(tip, linked.object_hash())
            .ok_or_else(|| failure("invalid branch tip"))?;
        let commit = linked.find_commit(id).map_err(failure)?;
        if has_private_data(
            linked.git_dir(),
            &refs,
            commit.message_raw().map_err(failure)?,
        )? || !super::retention::reflog_retained(&linked, &refs, "HEAD", id)?
        {
            return Ok(Some(CleanupBlocker::PrivateData));
        }
        let tree = commit.tree_id().map_err(failure)?;
        let committed = linked.index_from_tree(&tree).map_err(failure)?;
        let index = linked.open_index().map_err(failure)?;
        if committed.entries().len() != index.entries().len()
            || committed
                .entries()
                .iter()
                .zip(index.entries())
                .any(|(a, b)| {
                    a.path(&committed) != b.path(&index)
                        || a.mode != b.mode
                        || a.id != b.id
                        || b.stage_raw() != 0
                        || b.flags.contains(Flags::INTENT_TO_ADD)
                })
        {
            return Ok(Some(CHANGES));
        }
        if uses_filter(path, &index, cancellation)? {
            return Ok(Some(CleanupBlocker::Filter));
        }
        self.verify_stored_blobs(&index, cancellation)?;
        check_files(path, &index, cancellation)
    }
}
