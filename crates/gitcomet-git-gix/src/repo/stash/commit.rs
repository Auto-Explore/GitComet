//! Commits ticked files, hunks and lines through a temporary index, then
//! brings the real index up to date for those paths only.

use super::{GixRepo, Purpose, TemporaryIndex, failure, head_blob, oid_to_arc_str, stale};
use gitcomet_core::commit_identity::CommitIdentity;
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, CommitOperationOutcome, GitHooks, Result};
use gitcomet_core::stash::{CommitSelection, StashBlob, StashDiff, StashSelection};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The text a stale selection is reported with.
pub(in crate::repo) const SELECTION_CHANGED: &str = "Files changed. Review your selection.";

/// What the commit records for one path.
enum Entry {
    /// The working-folder file, added through Git so filters apply, or its
    /// removal when it is gone.
    Worktree,
    /// A prepared blob, or a removal.
    Blob(Option<StashBlob>),
}

impl GixRepo {
    pub(in crate::repo) fn commit_selected_impl(
        &self,
        selection: &CommitSelection,
        message: &str,
        identity: Option<&CommitIdentity>,
        hooks: GitHooks,
        amend: bool,
    ) -> Result<CommitOperationOutcome> {
        if selection.selected.is_empty() {
            return Err(failure("Select at least one change to commit."));
        }
        let repo = self.repo();
        if crate::refs::operation_state(&repo)?.is_some() {
            return Err(failure(
                "Finish or abort the operation in progress before committing selected changes.",
            ));
        }
        let mut lock = gix::lock::File::acquire_to_update_resource(
            repo.index_path(),
            gix::lock::acquire::Fail::Immediately,
            None,
            Default::default(),
        )
        .map_err(|error| {
            failure(format!(
                "Another Git process is using the staging area. Try again. ({error})"
            ))
        })?;
        let request = selection.as_stash_request();
        let validate = || {
            self.validate_stash(&request, Purpose::Commit)
                .map_err(|error| failure(format!("{SELECTION_CHANGED} {error}")))
        };
        validate()?;
        let entries = self.commit_entries(selection)?;
        let dir = tempfile::tempdir_in(repo.git_dir())?;
        let index = TemporaryIndex::new(self, dir.path().join("index"));
        let head = crate::repo::history::gix_head_id_or_none(&repo)?.map(|id| id.to_string());
        if amend && head.is_none() {
            return Err(failure("There is no commit to amend."));
        }
        index.read_tree(head.as_deref())?;
        index.update(entries.iter().filter_map(|(path, entry)| match entry {
            Entry::Blob(blob) => Some((path.as_path(), blob.as_ref())),
            Entry::Worktree => None,
        }))?;
        index.capture(
            entries
                .iter()
                .filter(|(_, entry)| matches!(entry, Entry::Worktree))
                .map(|(path, _)| path.as_path()),
        )?;
        validate()?;

        let local_branch = self.current_branch_name()?;
        let pre_head = self.head_commit_id_impl()?;
        let committed = self.commit_from_index_impl(
            message,
            identity,
            amend,
            hooks,
            Some(&dir.path().join("index")),
        );
        let post_head = self.head_commit_id_impl()?;
        // A failure after the commit object exists still leaves a commit.
        if let Err(error) = committed
            && post_head == pre_head
        {
            return Err(error);
        }
        let prepared = post_head
            .as_ref()
            .ok_or_else(|| failure("HEAD is missing after the commit."))
            .and_then(|head| {
                let real = TemporaryIndex::new(self, dir.path().join("real"));
                self.update_index_from(&real, head, entries.keys(), &mut lock)
            });
        let updated = prepared.and_then(|()| lock.commit().map(drop).map_err(failure));
        let staging_note = updated.err().map(|error| {
            format!("Commit created. The staging area could not be updated. Refresh. {error}")
        });
        Ok(CommitOperationOutcome {
            local_branch,
            pre_head,
            post_head,
            staging_note,
        })
    }

    /// The version to commit for each ticked path, and the old path of
    /// each ticked rename.
    fn commit_entries(&self, selection: &CommitSelection) -> Result<BTreeMap<PathBuf, Entry>> {
        let repo = self.repo();
        let tree = match crate::repo::history::gix_head_id_or_none(&repo)? {
            Some(_) => Some(repo.head_tree().map_err(failure)?),
            None => None,
        };
        let base = |path: &Path| match &tree {
            Some(tree) => head_blob(tree, path),
            None => Ok(None),
        };
        let mut entries = BTreeMap::new();
        for (path, choice) in &selection.selected {
            let file = selection
                .snapshot
                .files
                .get(path)
                .ok_or_else(|| stale(path))?;
            if let Some(from) = &file.rename_from
                && !selection.selected.contains_key(from)
            {
                entries.insert(from.clone(), Entry::Blob(None));
            }
            let entry = match choice {
                StashSelection::Whole => Entry::Worktree,
                StashSelection::Partial { diff, lines } => {
                    if !file.supports_lines()
                        || StashDiff::load(self, path, file, &CancellationToken::new())? != **diff
                    {
                        return Err(failure(format!("{SELECTION_CHANGED} {}", stale(path))));
                    }
                    let split = diff.partition(lines).map_err(failure)?;
                    let head = base(path)?;
                    let mode = file
                        .index
                        .as_ref()
                        .or(head.as_ref())
                        .or(file.worktree.as_ref())
                        .ok_or_else(|| stale(path))?
                        .mode;
                    Entry::Blob(
                        split
                            .saved
                            .worktree
                            .map(|text| -> Result<StashBlob> {
                                let id = repo.write_blob(text).map_err(failure)?;
                                Ok(StashBlob {
                                    mode,
                                    id: oid_to_arc_str(&id),
                                })
                            })
                            .transpose()?,
                    )
                }
            };
            entries.insert(path.clone(), entry);
        }
        Ok(entries)
    }

    /// Writes `head`'s entries for `paths` into the locked real index and
    /// leaves every other entry as it was. Reading them back from the commit
    /// keeps any change a hook made.
    fn update_index_from<'a>(
        &self,
        scratch: &TemporaryIndex<'_>,
        head: &CommitId,
        paths: impl Iterator<Item = &'a PathBuf>,
        lock: &mut gix::lock::File,
    ) -> Result<()> {
        let repo = self.repo();
        let id = gix::ObjectId::from_hex(head.as_ref().as_bytes()).map_err(failure)?;
        let tree = repo
            .find_commit(id)
            .map_err(failure)?
            .tree()
            .map_err(failure)?;
        let mut committed = Vec::new();
        for path in paths {
            committed.push((path.as_path(), head_blob(&tree, path)?));
        }
        scratch.copy_current()?;
        scratch.update(committed.iter().map(|(path, blob)| (*path, blob.as_ref())))?;
        scratch.prepare_lock(lock)
    }
}
