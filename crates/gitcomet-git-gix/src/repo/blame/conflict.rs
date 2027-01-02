//! Blame for the texts that the sides of a conflict bring. The index has these
//! texts, but not the commits that they are from.

use super::super::GixRepo;
use super::super::conflict_stages::{
    gix_blob_bytes_from_object_id_optional, gix_index_stage_object_id_optional,
};
use super::super::log::stash_reflog_lines;
use super::{IgnoreLists, path_exists_at_head, synthesize_uncommitted_blame};
use crate::refs::RootRef;
use crate::util::path_buf_from_git_bytes;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{BlameLine, ConflictSide, Result};
use gix::state::InProgress;
use std::path::{Path, PathBuf};

/// How many commits are searched for a file that has another name there. The
/// one that a running operation brings comes first.
const SEARCHED_COMMITS: usize = 4;

fn failure(action: &str, error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Backend(format!("{action}: {error}")))
}

/// The commits that the text of a side can be from, the most likely one first.
fn commits_of_side(repo: &gix::Repository, side: ConflictSide) -> Result<Vec<gix::ObjectId>> {
    if side == ConflictSide::Ours {
        return Ok(crate::refs::head_oid(repo)?.into_iter().collect());
    }
    let mut commits = Vec::new();
    if crate::refs::operation_state(repo)? == Some(InProgress::Merge) {
        commits.extend(crate::refs::single_merge_head(repo)?);
    }
    commits.extend(crate::refs::root_ref(repo, RootRef::CherryPick)?);
    commits.extend(crate::refs::root_ref(repo, RootRef::Rebase)?);
    // A revert brings what was there before the commit.
    if let Some(reverted) = crate::refs::root_ref(repo, RootRef::Revert)? {
        let commit = repo
            .find_commit(reverted)
            .map_err(|error| failure("read the reverted commit", error))?;
        commits.extend(commit.parent_ids().map(|id| id.detach()));
    }
    let stashes = stash_reflog_lines(repo, None)?;
    let stashes = stashes.into_iter().map(|stash| stash.new_oid);
    commits.extend(stashes.filter(|id| !id.is_null()));
    Ok(commits)
}

fn tree_of(repo: &gix::Repository, commit: gix::ObjectId) -> Result<gix::Tree<'_>> {
    let object = repo.find_object(commit);
    let object = object.map_err(|error| failure("read a commit of the conflict", error))?;
    let tree = object.peel_to_tree();
    tree.map_err(|error| failure("read the files of a commit", error))
}

/// Whether `tree` has `blob` at `path`. `None` if it has no such file.
fn has_blob_at(tree: &gix::Tree<'_>, path: &Path, blob: gix::ObjectId) -> Result<Option<bool>> {
    let entry = tree.lookup_entry_by_path(path);
    let entry = entry.map_err(|error| failure("look up a file of the conflict", error))?;
    Ok(entry.map(|entry| entry.object_id() == blob))
}

/// Which file of `tree` is `blob`: best one with the name that `path` ends in.
fn file_with_blob(
    tree: &gix::Tree<'_>,
    path: &Path,
    blob: gix::ObjectId,
) -> Result<Option<PathBuf>> {
    let files = tree.traverse().breadthfirst.files();
    let files = files.map_err(|error| failure("search the files of a commit", error))?;
    let mut found = None;
    for file in files.iter().filter(|file| file.oid == blob) {
        let own = path_buf_from_git_bytes(file.filepath.as_ref(), "the file of a conflict")?;
        if own.file_name() == path.file_name() {
            return Ok(Some(own));
        }
        found.get_or_insert(own);
    }
    Ok(found)
}

/// Where a side's text was committed: the commit, and the name it has there,
/// which is another one if a side renamed the file.
fn origin_of_side(
    repo: &gix::Repository,
    path: &Path,
    side: ConflictSide,
    blob: gix::ObjectId,
) -> Result<Option<(gix::ObjectId, PathBuf)>> {
    let mut without_file = Vec::new();
    for commit in commits_of_side(repo, side)? {
        match has_blob_at(&tree_of(repo, commit)?, path, blob)? {
            Some(true) => return Ok(Some((commit, path.to_path_buf()))),
            Some(false) => {}
            None => without_file.push(commit),
        }
    }
    for commit in without_file.into_iter().take(SEARCHED_COMMITS) {
        if let Some(own) = file_with_blob(&tree_of(repo, commit)?, path, blob)? {
            return Ok(Some((commit, own)));
        }
    }
    Ok(None)
}

impl GixRepo {
    /// Blame the text of `path` that `side` brings to its conflict.
    pub(in crate::repo) fn blame_conflict_side_impl(
        &self,
        path: &Path,
        side: ConflictSide,
    ) -> Result<Vec<BlameLine>> {
        let repo = self.repo_with_current_config()?;
        let stage = match side {
            ConflictSide::Ours => 2,
            ConflictSide::Theirs => 3,
        };
        let Some(blob) = gix_index_stage_object_id_optional(&repo, path, stage)? else {
            return Err(Error::new(ErrorKind::Backend(format!(
                "this side of the conflict has no {}",
                path.display()
            ))));
        };
        if let Some((commit, own)) = origin_of_side(&repo, path, side, blob)? {
            let mut lines = self.blame_file_impl(&own, Some(&commit.to_string()))?;
            if own != path {
                for line in &mut lines {
                    line.source_path.get_or_insert_with(|| own.clone());
                }
            }
            return Ok(lines);
        }
        // It was never committed: a patch that is applied, or local changes.
        let contents = gix_blob_bytes_from_object_id_optional(&repo, path, stage, Some(blob))?;
        let contents = contents.unwrap_or_default();
        if path_exists_at_head(&repo, path)? {
            let ignore_lists = IgnoreLists::read(&repo, &self.spec.workdir);
            self.blame_contents(&ignore_lists, path, path, contents)
        } else {
            let null = repo.object_hash().null();
            Ok(synthesize_uncommitted_blame(&contents, null))
        }
    }
}
