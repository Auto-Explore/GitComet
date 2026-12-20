use super::{failure, path_bytes};
use crate::repo::{GixRepo, oid_to_arc_str, status};
use crate::util::path_buf_from_git_bytes;
use gitcomet_core::domain::{CommitId, FileStatusKind};
use gitcomet_core::path_utils::validated_repo_relative_path;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::stash::{StashBlob, StashFile, StashRequest, StashSnapshot};
use gix::error::ResultExt as _;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn worktree_blob(
    root: &Path,
    path: &Path,
    hash: gix::hash::Kind,
) -> Result<Option<StashBlob>> {
    let path = validated_repo_relative_path(path)?;
    for ancestor in path
        .ancestors()
        .skip(1)
        .filter(|p| !p.as_os_str().is_empty())
    {
        match fs::symlink_metadata(root.join(ancestor)) {
            Ok(meta) if !meta.is_dir() => {
                return Err(failure(format!(
                    "Move {} out of the way before stashing.",
                    ancestor.display()
                )));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    let full = root.join(&path);
    let meta = match fs::symlink_metadata(&full) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let (mode, id) = if meta.is_symlink() {
        let target = fs::read_link(&full)?;
        (
            0o120000,
            gix::objs::compute_hash(
                hash,
                gix::objs::Kind::Blob,
                target.as_os_str().as_encoded_bytes(),
            ),
        )
    } else if meta.is_file() {
        #[cfg(unix)]
        let executable = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0;
        #[cfg(not(unix))]
        let executable = false;
        let mut file = fs::File::open(&full)?;
        (
            if executable { 0o100755 } else { 0o100644 },
            gix::objs::compute_stream_hash(
                hash,
                gix::objs::Kind::Blob,
                &mut file,
                meta.len(),
                &mut gix::progress::Discard,
                &Default::default(),
            ),
        )
    } else {
        return Err(failure(format!(
            "Cannot stash {} as a file.",
            path.display()
        )));
    };
    Ok(Some(StashBlob {
        mode,
        id: oid_to_arc_str(&id.map_err(failure)?),
    }))
}

fn staged_renames(
    repo: &gix::Repository,
    head: gix::ObjectId,
) -> Result<BTreeMap<PathBuf, PathBuf>> {
    let tree = repo
        .find_commit(head)
        .and_then(|c| c.tree_id())
        .map_err(failure)?;
    let mut renames = BTreeMap::new();
    status::tree_index_changes(repo, &tree.detach(), "stash renames", |change| {
        if let gix::diff::index::ChangeRef::Rewrite {
            location,
            source_location,
            copy: false,
            ..
        } = change
        {
            let to = path_buf_from_git_bytes(location.as_ref(), "stash destination").or_error()?;
            let from =
                path_buf_from_git_bytes(source_location.as_ref(), "stash source").or_error()?;
            renames.insert(to, from);
        }
        Ok(std::ops::ControlFlow::Continue(()))
    })?;
    Ok(renames)
}

/// What a snapshot is taken for; a commit may start before the first commit.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::repo) enum Purpose {
    Stash,
    Commit,
}

impl Purpose {
    fn verb(self) -> &'static str {
        match self {
            Self::Stash => "stashing",
            Self::Commit => "committing",
        }
    }
}

impl GixRepo {
    pub(in crate::repo) fn stash_snapshot_impl(
        &self,
        cancellation: &CancellationToken,
        restrict: Option<&StashRequest>,
        purpose: Purpose,
    ) -> Result<StashSnapshot> {
        let repo = self.repo();
        let head = match crate::repo::history::gix_head_id_or_none(&repo)? {
            Some(head) => Some(head),
            None if purpose == Purpose::Commit => None,
            None => {
                return Err(failure("Create an initial commit before stashing changes."));
            }
        };
        let status = self.status_cancellable_impl(cancellation)?;
        let index = status::current_index(&repo)?;
        if index.entries().iter().any(|e| e.stage_raw() != 0) {
            return Err(failure(format!(
                "Resolve conflicts before {} changes.",
                purpose.verb()
            )));
        }
        let mut files = BTreeMap::<PathBuf, StashFile>::new();
        let included = |p: &Path| restrict.is_none_or(|r| r.selected.contains_key(p));
        for entry in status.staged.iter().filter(|s| included(&s.path)) {
            files.entry(entry.path.clone()).or_default().staged = Some(entry.kind);
        }
        for entry in status.unstaged.iter().filter(|s| included(&s.path)) {
            files.entry(entry.path.clone()).or_default().unstaged = Some(entry.kind);
        }
        if let Some(head) = head
            && files
                .values()
                .any(|f| f.staged == Some(FileStatusKind::Renamed))
        {
            let mut renames = staged_renames(&repo, head)?;
            for (path, file) in &mut files {
                if file.staged == Some(FileStatusKind::Renamed) {
                    file.rename_from = Some(renames.remove(path).ok_or_else(|| stale(path))?);
                }
            }
        }
        let mut nested = Vec::new();
        for (path, file) in &mut files {
            cancellation.check_cancelled()?;
            let key = path_bytes(path)?;
            let entry = index.entry_by_path(key.as_slice().into());
            if entry.is_some_and(|e| e.mode == gix::index::entry::Mode::COMMIT)
                || fs::symlink_metadata(self.spec.workdir.join(path)).is_ok_and(|m| m.is_dir())
            {
                nested.push(path.clone());
                continue;
            }
            file.index = entry.map(|entry| StashBlob {
                mode: entry.mode.bits(),
                id: oid_to_arc_str(&entry.id),
            });
            file.worktree = worktree_blob(&self.spec.workdir, path, repo.object_hash())?;
            if restrict.is_some() {
                use gix::index::entry::Flags;
                if entry.is_some_and(|entry| {
                    entry.flags.intersects(
                        Flags::ASSUME_VALID | Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD,
                    )
                }) {
                    return Err(failure(format!(
                        "Cannot safely use {} with its current index flags.",
                        path.display()
                    )));
                }
                if file.staged == Some(FileStatusKind::Deleted)
                    && file.unstaged.is_none()
                    && file.worktree.is_some()
                {
                    return Err(failure(format!(
                        "Move the ignored file at {} before {} its staged deletion.",
                        path.display(),
                        purpose.verb()
                    )));
                }
            }
        }
        for path in nested {
            files.remove(&path);
        }
        let head = head.unwrap_or_else(|| repo.object_hash().null());
        Ok(StashSnapshot {
            head: CommitId(oid_to_arc_str(&head)),
            files,
        })
    }

    pub(super) fn validate_stash(&self, request: &StashRequest, purpose: Purpose) -> Result<()> {
        let current =
            self.stash_snapshot_impl(&CancellationToken::new(), Some(request), purpose)?;
        if current.head != request.snapshot.head {
            return Err(failure("HEAD changed since the stash was prepared."));
        }
        for path in request.selected.keys() {
            if !current.files.contains_key(path)
                || current.files.get(path) != request.snapshot.files.get(path)
            {
                return Err(stale(path));
            }
        }
        Ok(())
    }
}

pub(super) fn stale(path: &Path) -> gitcomet_core::error::Error {
    failure(format!(
        "{} changed since the stash was prepared.",
        path.display()
    ))
}
