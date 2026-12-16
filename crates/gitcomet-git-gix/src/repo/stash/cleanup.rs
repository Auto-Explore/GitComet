use super::{Edit, Edits, GixRepo, TemporaryIndex, failure, stale, worktree_blob};
use gitcomet_core::domain::CommitId;
use gitcomet_core::path_utils::OPERATION_AREA_PREFIX;
use gitcomet_core::services::Result;
use gitcomet_core::stash::StashBlob;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct Cleanup {
    dir: tempfile::TempDir,
    after: BTreeMap<PathBuf, Option<StashBlob>>,
}

impl GixRepo {
    pub(super) fn prepare_stash_cleanup(
        &self,
        index: &TemporaryIndex<'_>,
        edits: &Edits,
        lock: &mut gix::lock::File,
    ) -> Result<Cleanup> {
        index.copy_current()?;
        index.update(
            edits
                .iter()
                .map(|(path, edit)| (path.as_path(), edit.remaining_index.as_ref())),
        )?;
        index.prepare_lock(lock)?;

        let dir = tempfile::Builder::new()
            .prefix(OPERATION_AREA_PREFIX)
            .tempdir_in(&self.spec.workdir)?;
        let checkout = dir.path().join("new");
        fs::create_dir(&checkout)?;
        index.read_tree(None)?;
        index.update(
            edits
                .iter()
                .map(|(path, edit)| (path.as_path(), edit.remaining_worktree.as_ref())),
        )?;
        index.checkout(
            &checkout,
            edits.iter().filter_map(|(path, edit)| {
                edit.remaining_worktree.as_ref().map(|_| path.as_path())
            }),
        )?;
        let hash = self.repo().object_hash();
        let mut after = BTreeMap::new();
        for (path, edit) in edits {
            let actual = worktree_blob(&checkout, path, hash)?;
            if actual.is_some() != edit.remaining_worktree.is_some() {
                return Err(failure(format!(
                    "Could not prepare {} for checkout.",
                    path.display()
                )));
            }
            after.insert(path.clone(), actual);
        }
        Ok(Cleanup { dir, after })
    }

    pub(super) fn finish_stash_cleanup(
        &self,
        head: &CommitId,
        edits: &Edits,
        cleanup: Cleanup,
        lock: gix::lock::File,
    ) -> Result<()> {
        let root = &self.spec.workdir;
        let hash = self.repo().object_hash();
        let mut touched = Vec::new();
        let apply = || -> Result<()> {
            if self.head_commit_id_impl()?.as_ref() != Some(head) {
                return Err(failure("HEAD changed before cleanup."));
            }
            for (path, edit) in edits {
                if worktree_blob(root, path, hash)? != edit.original {
                    return Err(stale(path));
                }
            }
            for (path, edit) in edits {
                if edit.original == cleanup.after[path] {
                    continue;
                }
                cleanup
                    .replace(root, path, edit, &mut touched, hash)
                    .map_err(|error| error.with_context("clean up stashed changes", Some(path)))?;
            }
            for (path, expected) in &cleanup.after {
                if &worktree_blob(root, path, hash)? != expected {
                    return Err(stale(path));
                }
            }
            lock.commit().map_err(failure)?;
            Ok(())
        };
        if let Err(error) = apply() {
            let paths = edits
                .keys()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            if let Err(rollback) = cleanup.restore(root, &touched, hash) {
                let saved = cleanup.dir.keep();
                return Err(failure(format!(
                    "{error}. {rollback}. Review {paths}. Original files are in {}.",
                    saved.display()
                )));
            }
            return Err(failure(format!(
                "{error}. Local changes remain in {paths}."
            )));
        }
        Ok(())
    }
}

impl Cleanup {
    fn replace<'a>(
        &self,
        root: &Path,
        path: &'a Path,
        edit: &Edit,
        touched: &mut Vec<&'a Path>,
        hash: gix::hash::Kind,
    ) -> Result<()> {
        let dest = root.join(path);
        let old = self.dir.path().join("old");
        if edit.original.is_some() {
            let backup = old.join(path);
            fs::create_dir_all(backup.parent().ok_or_else(|| stale(path))?)?;
            fs::rename(&dest, backup)?;
        }
        touched.push(path);
        if worktree_blob(&old, path, hash)? != edit.original {
            return Err(stale(path));
        }
        if edit.remaining_worktree.is_some() {
            fs::create_dir_all(dest.parent().ok_or_else(|| stale(path))?)?;
            let prepared =
                tempfile::TempPath::try_from_path(self.dir.path().join("new").join(path))?;
            prepared
                .persist_noclobber(dest)
                .map_err(|error| failure(error.error))?;
        }
        Ok(())
    }

    fn restore(&self, root: &Path, touched: &[&Path], hash: gix::hash::Kind) -> Result<()> {
        let old = self.dir.path().join("old");
        for &path in touched.iter().rev() {
            let dest = root.join(path);
            if let Some(current) = worktree_blob(root, path, hash)? {
                if Some(&current) != self.after[path].as_ref() {
                    return Err(stale(path));
                }
                fs::remove_file(&dest)?;
            }
            if worktree_blob(&old, path, hash)?.is_some() {
                fs::hard_link(old.join(path), dest)?;
            }
        }
        Ok(())
    }
}
