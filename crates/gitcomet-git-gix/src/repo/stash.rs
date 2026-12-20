mod cleanup;
mod commit;
mod index;
mod snapshot;

use super::{GixRepo, oid_to_arc_str};
use crate::util::{run_git_capture, run_git_simple};
use gitcomet_core::domain::{CommitId, FileStatusKind};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::stash::{
    StashBlob, StashDiff, StashFile, StashOutcome, StashRequest, StashSelection,
};
use index::TemporaryIndex;
pub(in crate::repo) use snapshot::Purpose;
use snapshot::{stale, worktree_blob};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn failure(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Backend(error.to_string()))
}

fn path_bytes(path: &Path) -> Result<Vec<u8>> {
    let bytes = gix::path::into_bstr(path).map_err(failure)?;
    Ok(gix::path::to_unix_separators_on_windows(bytes).to_vec())
}

enum SavedWorktree {
    Tracked,
    Untracked,
    Partial(Option<StashBlob>),
}

struct Edit {
    original: Option<StashBlob>,
    saved_index: Option<StashBlob>,
    saved_worktree: SavedWorktree,
    update_index: bool,
    remaining_index: Option<StashBlob>,
    remaining_worktree: Option<StashBlob>,
}

type Edits = BTreeMap<PathBuf, Edit>;

fn head_blob(tree: &gix::Tree<'_>, path: &Path) -> Result<Option<StashBlob>> {
    let Some(entry) = tree.lookup_entry_by_path(path).map_err(failure)? else {
        return Ok(None);
    };
    if !entry.mode().is_blob() && !entry.mode().is_link() {
        return Err(failure(format!(
            "Cannot stash {} as a file.",
            path.display()
        )));
    }
    Ok(Some(StashBlob {
        mode: entry.mode().value().into(),
        id: oid_to_arc_str(&entry.object_id()),
    }))
}

fn whole(file: &StashFile, base: Option<StashBlob>) -> Edit {
    let untracked = file.unstaged == Some(FileStatusKind::Untracked) && file.staged.is_none();
    Edit {
        original: file.worktree.clone(),
        saved_index: file.index.clone(),
        saved_worktree: if untracked {
            SavedWorktree::Untracked
        } else {
            SavedWorktree::Tracked
        },
        update_index: file.index != base,
        remaining_index: base.clone(),
        remaining_worktree: base,
    }
}

impl GixRepo {
    fn prepare_stash_edits(&self, request: &StashRequest) -> Result<Edits> {
        let repo = self.repo();
        let tree = repo.head_tree().map_err(failure)?;
        let mut edits = Edits::new();
        for (path, selection) in &request.selected {
            let file = request
                .snapshot
                .files
                .get(path)
                .ok_or_else(|| stale(path))?;
            let base = head_blob(&tree, path)?;
            if let Some(from) = &file.rename_from {
                if request.selected.contains_key(from)
                    || worktree_blob(&self.spec.workdir, from, repo.object_hash())?.is_some()
                {
                    return Err(failure(format!(
                        "Move {} out of the way before stashing the rename.",
                        from.display()
                    )));
                }
                edits.insert(
                    from.clone(),
                    whole(&StashFile::default(), head_blob(&tree, from)?),
                );
            }
            if file.staged.is_none() && base != file.index {
                return Err(stale(path));
            }
            let edit = match selection {
                StashSelection::Whole => whole(file, base),
                StashSelection::Partial { diff, lines } => {
                    if !file.supports_lines()
                        || StashDiff::load(self, path, file, &CancellationToken::new())? != **diff
                    {
                        return Err(stale(path));
                    }
                    let split = diff.partition(lines).map_err(failure)?;
                    let mode = file
                        .index
                        .as_ref()
                        .or(base.as_ref())
                        .ok_or_else(|| stale(path))?
                        .mode;
                    let write = |text: Option<String>| -> Result<Option<StashBlob>> {
                        text.map(|value| {
                            let id = repo.write_blob(value).map_err(failure)?;
                            Ok(StashBlob {
                                mode,
                                id: oid_to_arc_str(&id),
                            })
                        })
                        .transpose()
                    };
                    let remaining_index = write(split.remaining.index)?;
                    Edit {
                        original: file.worktree.clone(),
                        saved_index: write(split.saved.index)?,
                        saved_worktree: SavedWorktree::Partial(write(split.saved.worktree)?),
                        update_index: file.index != remaining_index,
                        remaining_index,
                        remaining_worktree: write(split.remaining.worktree)?,
                    }
                }
            };
            edits.insert(path.clone(), edit);
        }
        Ok(edits)
    }

    fn stash_commit(&self, tree: &str, parents: &[&str], message: &str) -> Result<String> {
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["commit-tree", tree]);
        for parent in parents {
            cmd.args(["-p", parent]);
        }
        cmd.args(["-m", message]);
        Ok(run_git_capture(cmd, "git commit-tree")?.trim().to_owned())
    }

    fn build_stash(
        &self,
        index: &TemporaryIndex<'_>,
        edits: &Edits,
        head: &str,
        branch: &str,
        message: &str,
    ) -> Result<String> {
        index.read_tree(Some(head))?;
        index.update(
            edits
                .iter()
                .map(|(path, edit)| (path.as_path(), edit.saved_index.as_ref())),
        )?;
        let staged = self.stash_commit(
            &index.write_tree()?,
            &[head],
            &format!("index on {branch}: {head}"),
        )?;

        index.capture(edits.iter().filter_map(|(path, edit)| {
            matches!(edit.saved_worktree, SavedWorktree::Tracked).then_some(path.as_path())
        }))?;
        index.update(
            edits
                .iter()
                .filter_map(|(path, edit)| match &edit.saved_worktree {
                    SavedWorktree::Partial(blob) => Some((path.as_path(), blob.as_ref())),
                    _ => None,
                }),
        )?;
        let worktree = index.write_tree()?;

        let mut untracked = edits
            .iter()
            .filter_map(|(path, edit)| {
                matches!(edit.saved_worktree, SavedWorktree::Untracked).then_some(path.as_path())
            })
            .peekable();
        if untracked.peek().is_none() {
            return self.stash_commit(&worktree, &[head, &staged], message);
        }
        index.read_tree(None)?;
        index.capture(untracked)?;
        let extra = self.stash_commit(
            &index.write_tree()?,
            &[],
            &format!("untracked files on {branch}: {head}"),
        )?;
        self.stash_commit(&worktree, &[head, &staged, &extra], message)
    }

    pub(super) fn stash_create_selected_impl(
        &self,
        request: &StashRequest,
    ) -> Result<StashOutcome> {
        if request.selected.is_empty() || request.message.trim().is_empty() {
            return Err(failure(
                "Enter a stash name and select at least one change.",
            ));
        }
        let repo = self.repo();
        let mut lock = gix::lock::File::acquire_to_update_resource(
            repo.index_path(),
            gix::lock::acquire::Fail::Immediately,
            None,
            Default::default(),
        )
        .map_err(failure)?;
        self.validate_stash(request, Purpose::Stash)?;
        let edits = self.prepare_stash_edits(request)?;
        let branch = self
            .current_branch_name()?
            .unwrap_or_else(|| "(no branch)".to_owned());
        let message = format!("On {branch}: {}", request.message.trim());
        let dir = tempfile::tempdir_in(repo.git_dir())?;
        let index = TemporaryIndex::new(self, dir.path().join("index"));
        let id = self.build_stash(
            &index,
            &edits,
            request.snapshot.head.as_ref(),
            &branch,
            &message,
        )?;
        let cleanup = self.prepare_stash_cleanup(&index, &edits, &mut lock)?;
        self.validate_stash(request, Purpose::Stash)?;
        let mut store = self.git_workdir_cmd();
        store.args(["stash", "store", "-m", &message, &id]);
        run_git_simple(store, "git stash store")?;

        match self.finish_stash_cleanup(&request.snapshot.head, &edits, cleanup, lock) {
            Ok(()) => Ok(StashOutcome::Created),
            Err(error) => Ok(StashOutcome::CleanupIncomplete {
                stash: CommitId(id.into()),
                detail: error.to_string(),
            }),
        }
    }
}
