use super::{gix_first_parent_optional, gix_revision_path_blob_entry_optional};
use crate::repo::{GixRepo, history, status};
use crate::util::{
    disable_fsmonitor, path_buf_from_git_bytes, run_git_capture_bytes_cancellable,
    run_git_parsed_stdout_cancellable,
};
use gitcomet_core::domain::{DiffArea, DiffTarget, ExternalDiffFiles, FileStatusKind};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::validated_repo_relative_path;
use gitcomet_core::services::{CancellationToken, Result};
use gix::error::ResultExt as _;
use std::borrow::Cow;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

mod filters;

enum Input {
    Absent,
    Worktree,
    Blob(CheckoutBlob),
}

struct CheckoutBlob {
    id: gix::ObjectId,
    link: bool,
    attribute_tree: Option<gix::ObjectId>,
}

fn unavailable(path: &Path) -> Error {
    Error::new(ErrorKind::Backend(format!(
        "The required version of {} is unavailable.",
        path.display()
    )))
}

fn revision(repo: &gix::Repository, rev: &str, path: &Path) -> Result<Input> {
    let entry =
        gix_revision_path_blob_entry_optional(repo, rev, path)?.ok_or_else(|| unavailable(path))?;
    Ok(Input::Blob(CheckoutBlob {
        id: entry.object_id,
        link: entry.mode.is_link(),
        attribute_tree: repo.is_bare().then_some(entry.tree_id),
    }))
}

fn index_blob(id: gix::ObjectId, mode: gix::index::entry::Mode) -> Result<CheckoutBlob> {
    use gix::index::entry::Mode;
    match mode {
        Mode::FILE | Mode::FILE_EXECUTABLE | Mode::SYMLINK => Ok(CheckoutBlob {
            id,
            link: mode == Mode::SYMLINK,
            attribute_tree: None,
        }),
        _ => Err(Error::new(ErrorKind::Unsupported(
            "Select a regular file or symlink.",
        ))),
    }
}

fn git_path(path: &Path) -> Result<Cow<'_, gix::bstr::BStr>> {
    let key = gix::path::into_bstr(path).map_err(|_| unavailable(path))?;
    Ok(gix::path::to_unix_separators_on_windows(key))
}

fn index(repo: &gix::Repository, path: &Path) -> Result<Input> {
    let index = status::current_index(repo)?;
    let key = git_path(path)?;
    let entry = index
        .entry_by_path_and_stage(key.as_ref(), gix::index::entry::Stage::Unconflicted)
        .ok_or_else(|| unavailable(path))?;
    index_blob(entry.id, entry.mode).map(Input::Blob)
}

fn skipped_worktree_blob(repo: &gix::Repository, path: &Path) -> Result<Option<CheckoutBlob>> {
    use gix::index::entry::{Flags, Stage};

    let index = status::current_index(repo)?;
    let key = git_path(path)?;
    if let Some(entry) = index.entry_by_path_and_stage(key.as_ref(), Stage::Unconflicted) {
        return entry
            .flags
            .contains(Flags::SKIP_WORKTREE)
            .then(|| index_blob(entry.id, entry.mode))
            .transpose();
    }
    if index.is_sparse() {
        for (slash, _) in key.iter().enumerate().filter(|(_, byte)| **byte == b'/') {
            if let Some(dir) = index.entry_by_path_and_stage(&key[..=slash], Stage::Unconflicted)
                && dir.mode.is_sparse()
                && dir.flags.contains(Flags::SKIP_WORKTREE)
            {
                let tree = repo.find_tree(dir.id).map_err(|_| unavailable(path))?;
                let entry = tree
                    .lookup_entry_by_path(
                        gix::path::from_byte_slice(&key[slash + 1..])
                            .map_err(|_| unavailable(path))?,
                    )
                    .map_err(|_| unavailable(path))?
                    .ok_or_else(|| unavailable(path))?;
                if !entry.mode().is_blob_or_symlink() {
                    return Err(unavailable(path));
                }
                return Ok(Some(CheckoutBlob {
                    id: entry.object_id(),
                    link: entry.mode().is_link(),
                    attribute_tree: None,
                }));
            }
        }
    }
    Ok(None)
}

fn staged_rename(repo: &gix::Repository, path: &Path) -> Result<(PathBuf, Input, Input)> {
    use gix::diff::index::ChangeRef;
    use std::ops::ControlFlow;

    let head = history::gix_head_id_or_none(repo)?.ok_or_else(|| unavailable(path))?;
    let tree = status::tree_id_for_commit(repo, &head)?;
    let destination = git_path(path)?;
    let mut rename = None;
    status::tree_index_changes(repo, &tree, "find staged rename", |change| {
        if let ChangeRef::Rewrite {
            location,
            source_location,
            source_id,
            source_entry_mode,
            id,
            entry_mode,
            copy: false,
            ..
        } = change
            && location == destination
        {
            let source =
                path_buf_from_git_bytes(&source_location, "staged rename source").or_error()?;
            rename = Some((
                validated_repo_relative_path(&source).or_error()?,
                Input::Blob(index_blob(source_id.into_owned(), source_entry_mode).or_error()?),
                Input::Blob(index_blob(id.into_owned(), entry_mode).or_error()?),
            ));
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    })?;
    rename.ok_or_else(|| unavailable(path))
}

fn inputs(
    repo: &gix::Repository,
    target: &DiffTarget,
    path: &Path,
    kind: FileStatusKind,
) -> Result<(PathBuf, Input, Input)> {
    let has_old = match kind {
        FileStatusKind::Untracked => false,
        FileStatusKind::Added => target.old_file_path().is_some(),
        FileStatusKind::Deleted | FileStatusKind::Modified => true,
        FileStatusKind::Renamed => {
            if matches!(
                target,
                DiffTarget::WorkingTree {
                    area: DiffArea::Staged,
                    ..
                }
            ) {
                return staged_rename(repo, path);
            }
            if target.old_file_path().is_none() {
                return Err(unavailable(path));
            }
            true
        }
        FileStatusKind::Conflicted => {
            return Err(Error::new(ErrorKind::Unsupported(
                "Use the merge tool for conflicts.",
            )));
        }
    };
    let old_path = validated_repo_relative_path(target.old_file_path().unwrap_or(path))?;
    let old = if !has_old {
        Input::Absent
    } else {
        match target {
            DiffTarget::WorkingTree {
                area: DiffArea::Unstaged,
                ..
            } => index(repo, &old_path)?,
            DiffTarget::WorkingTree {
                area: DiffArea::Staged,
                ..
            } => revision(repo, "HEAD", &old_path)?,
            DiffTarget::Commit { commit_id, .. } => {
                let parent = gix_first_parent_optional(repo, commit_id.as_ref())?
                    .ok_or_else(|| unavailable(&old_path))?;
                revision(repo, &parent, &old_path)?
            }
            DiffTarget::CommitRange { from_commit_id, .. } => {
                revision(repo, from_commit_id.as_ref(), &old_path)?
            }
        }
    };
    let new = if kind == FileStatusKind::Deleted {
        Input::Absent
    } else {
        match target {
            DiffTarget::WorkingTree {
                area: DiffArea::Unstaged,
                ..
            }
            | DiffTarget::CommitRange {
                to_commit_id: None, ..
            } => Input::Worktree,
            DiffTarget::WorkingTree {
                area: DiffArea::Staged,
                ..
            } => index(repo, path)?,
            DiffTarget::Commit { commit_id, .. }
            | DiffTarget::CommitRange {
                to_commit_id: Some(commit_id),
                ..
            } => revision(repo, commit_id.as_ref(), path)?,
        }
    };
    Ok((old_path, old, new))
}

impl GixRepo {
    pub(in crate::repo) fn write_external_diff_impl(
        &self,
        target: &DiffTarget,
        kind: FileStatusKind,
        directory: &Path,
        cancellation: &CancellationToken,
    ) -> Result<ExternalDiffFiles> {
        cancellation.check_cancelled()?;
        if target
            .worktree()
            .is_some_and(|root| root != self.spec.workdir)
        {
            return Err(Error::new(ErrorKind::Unsupported(
                "Open the linked worktree to compare its files.",
            )));
        }
        let path = target
            .file_path()
            .ok_or_else(|| Error::new(ErrorKind::Unsupported("Select one file to compare.")))?;
        let path = validated_repo_relative_path(path)?;
        let repo = self.repo_with_current_config()?;
        let (old_path, old, new) = inputs(&repo, target, &path, kind)?;
        let write = |side: &str, name: &Path, input| -> Result<PathBuf> {
            cancellation.check_cancelled()?;
            let file_name = name.file_name().ok_or_else(|| unavailable(name))?;
            gitcomet_core::filesystem::validate_name(file_name)?;
            let folder = directory.join(side);
            fs::create_dir(&folder)?;
            let destination = folder.join(file_name);
            let mut file = File::create_new(&destination)?;
            match input {
                Input::Absent => return Ok(destination),
                Input::Worktree => {
                    if let Err(error) = copy_worktree(&self.spec.workdir, name, &mut file) {
                        if error.kind() == io::ErrorKind::NotFound
                            && matches!(target, DiffTarget::CommitRange { .. })
                            && let Some(blob) = skipped_worktree_blob(&repo, name)?
                        {
                            file = self.checkout_blob(&repo, name, blob, file, cancellation)?;
                        } else {
                            return Err(
                                Error::from(error).with_context("read working file", Some(name))
                            );
                        }
                    }
                }
                Input::Blob(blob) => {
                    file = self.checkout_blob(&repo, name, blob, file, cancellation)?;
                }
            }
            self.resolve_external_diff_payload(&repo, &mut file, name)?;
            Ok(destination)
        };
        Ok(ExternalDiffFiles {
            old: write("old", &old_path, old)?,
            new: write("new", &path, new)?,
        })
    }

    fn checkout_blob(
        &self,
        repo: &gix::Repository,
        path: &Path,
        blob: CheckoutBlob,
        mut file: File,
        cancellation: &CancellationToken,
    ) -> Result<File> {
        let mut command = self.git_workdir_cmd();
        if blob.link {
            command.args(["cat-file", "blob"]);
        } else {
            let mut attributes = self.git_workdir_cmd();
            disable_fsmonitor(&mut attributes);
            disable_fsmonitor(&mut command);
            if let Some(tree) = blob.attribute_tree {
                let source = format!("--attr-source={tree}");
                command.arg(&source);
                attributes.arg(&source);
            }
            let key = git_path(path)?;
            let name = gix::path::from_byte_slice(&key).map_err(|_| unavailable(path))?;
            attributes
                .args(["check-attr", "-z", "--all", "--"])
                .arg(name);
            let attributes =
                run_git_capture_bytes_cancellable(attributes, "git check-attr", cancellation)?;
            filters::configure(
                &mut command,
                self.git_workdir_cmd(),
                repo,
                &attributes,
                cancellation,
            )?;
            let mut path_arg = OsString::from("--path=");
            path_arg.push(name);
            command.args(["cat-file", "--filters"]).arg(path_arg);
        }
        command.arg(blob.id.to_string());
        run_git_parsed_stdout_cancellable(
            command,
            "git cat-file",
            false,
            cancellation,
            move |mut stdout| {
                io::copy(&mut stdout, &mut file)?;
                Ok(file)
            },
        )
        .map_err(|e| e.with_context("prepare external diff", Some(path)))
    }
}

#[cfg(unix)]
fn copy_worktree(root: &Path, path: &Path, output: &mut File) -> io::Result<()> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, open, openat, readlinkat, statat};

    let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut parent = open(root, directory, Mode::empty())?;
    for component in path.parent().unwrap().components() {
        parent = openat(
            &parent,
            component.as_os_str(),
            directory | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
    }
    let name = path.file_name().unwrap();
    let mode = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode;
    match FileType::from_raw_mode(mode) {
        FileType::Symlink => output.write_all(readlinkat(&parent, name, Vec::new())?.to_bytes()),
        FileType::RegularFile => {
            let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
            let file = File::from(openat(&parent, name, flags, Mode::empty())?);
            copy_regular_file(file, output)
        }
        _ => Err(io::Error::other("Expected a regular file or symlink.")),
    }
}

#[cfg(windows)]
fn copy_worktree(root: &Path, path: &Path, output: &mut File) -> io::Result<()> {
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const REPARSE_POINT: u32 = 0x400;
    const SHARE_READ_WRITE: u32 = 3;

    let mut parents = Vec::new();
    let mut full = root.to_path_buf();
    for component in path.parent().unwrap().components() {
        gitcomet_core::filesystem::validate_name(component.as_os_str())?;
        full.push(component);
        let parent = File::options()
            .access_mode(0)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(&full)?;
        let metadata = parent.metadata()?;
        if !metadata.is_dir() || metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(io::Error::other("Expected a worktree directory."));
        }
        parents.push(parent);
    }
    full.push(path.file_name().unwrap());
    if fs::symlink_metadata(&full)?.is_symlink() {
        let link = fs::read_link(full)?;
        return output.write_all(
            gix::path::into_bstr(link)
                .map_err(|_| io::Error::other("Invalid link text."))?
                .as_ref(),
        );
    }
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(full)?;
    if file.metadata()?.file_attributes() & REPARSE_POINT != 0 {
        return Err(io::Error::other("Expected a worktree file."));
    }
    copy_regular_file(file, output)
}

fn copy_regular_file(mut file: File, output: &mut File) -> io::Result<()> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file."));
    }
    io::copy(&mut file, output)?;
    Ok(())
}
