//! The shelf's storage under the common Git directory, and the Git commands
//! that save, remove and re-apply its patches. See `gitcomet_core::shelf`.

mod staged;

use super::GixRepo;
use crate::util::{
    git_command_timeout, push_literal_paths, run_git_capture, run_git_capture_bytes,
    run_git_raw_output, run_git_simple, run_git_with_stdin_capture,
};
use gitcomet_core::domain::{CommitId, FileStatusKind};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result, SequencerState};
use gitcomet_core::shelf::{
    self, CHANGES_FILE, FILES_FILE, META_FILE, PatchName, ShelfEntry, ShelfFile, ShelfFileStatus,
    ShelfId, ShelfRequest, ShelfRestoreOutcome,
};
use gitcomet_core::stash::StashFile;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn failure(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

/// One file to save: where its patch comes from and how to undo it locally.
struct Planned {
    file: ShelfFile,
    /// Whether `HEAD` has the file at `file.path`.
    in_head: bool,
}

impl GixRepo {
    fn shelf_dir(&self) -> PathBuf {
        self.common_dir_impl().join(shelf::directory_name())
    }

    /// The shelf folder, refusing one that is a link: entries are deleted
    /// with their folder, which must never follow a link elsewhere.
    fn checked_shelf_dir(&self) -> Result<Option<PathBuf>> {
        let dir = self.shelf_dir();
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(Some(dir)),
            Ok(_) => Err(failure(format!(
                "{} is not a plain folder. Move it away to use the shelf.",
                dir.display()
            ))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn entry_dir(&self, id: &ShelfId) -> Result<PathBuf> {
        let dir = self
            .checked_shelf_dir()?
            .ok_or_else(|| failure("The shelf entry no longer exists."))?;
        let entry = dir.join(id.as_str());
        match fs::symlink_metadata(&entry) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(entry),
            _ => Err(failure("The shelf entry no longer exists.")),
        }
    }

    pub(super) fn shelf_list_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<ShelfEntry>> {
        let Some(dir) = self.checked_shelf_dir()? else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        for item in fs::read_dir(&dir)? {
            cancellation.check_cancelled()?;
            let Ok(item) = item else { continue };
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if ShelfId::parse(&name).is_none()
                || !item
                    .file_type()
                    .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
            {
                continue;
            }
            let read = |file: &str| fs::read_to_string(item.path().join(file)).ok();
            if let (Some(meta), Some(files)) = (read(META_FILE), read(FILES_FILE))
                && let Some(entry) = ShelfEntry::parse(&name, &meta, &files)
            {
                entries.push(entry);
            }
        }
        entries.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(entries)
    }

    pub(super) fn shelf_file_patch_impl(&self, id: &ShelfId, path: &Path) -> Result<String> {
        let entry = self.read_entry(id)?;
        let file = entry
            .file(path)
            .ok_or_else(|| failure("The file is not in this shelf entry."))?;
        let bytes = fs::read(self.entry_dir(id)?.join(file.patch.as_str()))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_entry(&self, id: &ShelfId) -> Result<ShelfEntry> {
        let dir = self.entry_dir(id)?;
        let meta = fs::read_to_string(dir.join(META_FILE))?;
        let files = fs::read_to_string(dir.join(FILES_FILE))?;
        ShelfEntry::parse(id.as_str(), &meta, &files)
            .ok_or_else(|| failure("The shelf entry is damaged."))
    }

    pub(super) fn shelf_create_impl(
        &self,
        request: &ShelfRequest,
        cancellation: &CancellationToken,
    ) -> Result<ShelfEntry> {
        request
            .validate()
            .map_err(|error| failure(error.to_string()))?;
        let repo = self.repo();
        let head = crate::repo::history::gix_head_id_or_none(&repo)?
            .ok_or_else(|| failure("Make the first commit before shelving changes."))?;
        let head = CommitId(super::oid_to_arc_str(&head));
        if head != request.expected_head {
            return Err(failure(
                "HEAD moved since the dialog opened. Refresh and try again.",
            ));
        }
        if self.sequencer_state_impl()? != SequencerState::None || self.git_dir_has("MERGE_HEAD") {
            return Err(failure(
                "Finish or abort the merge, rebase or cherry-pick before shelving.",
            ));
        }
        let snapshot = self.stash_snapshot_impl(cancellation, None)?;
        let plan = self.plan_shelf(request, &snapshot.files)?;
        self.refuse_filtered(&plan)?;
        if !request.keep_local {
            self.refuse_unsaved_versions(&head, &plan, &snapshot.files)?;
        }

        let now = std::time::SystemTime::now();
        let id = ShelfId::for_time(now);
        let entry = ShelfEntry {
            id: id.clone(),
            time: now
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs() as i64),
            branch: self.current_branch_name()?,
            base: head.clone(),
            name: request.name.trim().to_owned(),
            files: plan.iter().map(|planned| planned.file.clone()).collect(),
        };

        let root = self.shelf_dir();
        if self.checked_shelf_dir()?.is_none() {
            fs::create_dir_all(&root)?;
        }
        let staging = tempfile::Builder::new()
            .prefix(&format!(".{id}."))
            .tempdir_in(&root)?;
        let mut all = Vec::new();
        for planned in &plan {
            cancellation.check_cancelled()?;
            let patch = self.file_patch(&head, planned)?;
            all.extend_from_slice(&patch);
            fs::write(staging.path().join(planned.file.patch.as_str()), &patch)?;
        }
        fs::write(staging.path().join(CHANGES_FILE), &all)?;
        fs::write(staging.path().join(FILES_FILE), entry.files_text())?;
        fs::write(staging.path().join(META_FILE), entry.meta_text())?;
        let staged = staging.keep();
        let final_dir = root.join(id.as_str());
        if let Err(error) = fs::rename(&staged, &final_dir) {
            let _ = fs::remove_dir_all(&staged);
            return Err(error.into());
        }

        // Nothing local is touched until every patch reads back from disk.
        let verified = self.read_entry(&id).and_then(|saved| {
            for file in &saved.files {
                let bytes = fs::read(final_dir.join(file.patch.as_str()))?;
                if bytes.is_empty() {
                    return Err(failure(format!(
                        "The patch for {} came out empty.",
                        file.path.display()
                    )));
                }
            }
            Ok(saved)
        });
        let saved = match verified {
            Ok(saved) => saved,
            Err(error) => {
                let _ = fs::remove_dir_all(&final_dir);
                return Err(error);
            }
        };
        if !request.keep_local {
            self.remove_shelved(&head, &plan).map_err(|error| {
                failure(format!(
                    "The changes are on the shelf as “{}”, but removing them from the working folder failed: {error}",
                    saved.name
                ))
            })?;
        }
        Ok(saved)
    }

    fn git_dir_has(&self, name: &str) -> bool {
        self.repo().git_dir().join(name).exists()
    }

    fn plan_shelf(
        &self,
        request: &ShelfRequest,
        files: &std::collections::BTreeMap<PathBuf, StashFile>,
    ) -> Result<Vec<Planned>> {
        let mut plan = Vec::new();
        for (n, path) in request.paths.iter().enumerate() {
            let file = files.get(path).ok_or_else(|| {
                failure(format!(
                    "{} has no changes any more. Refresh and try again.",
                    path.display()
                ))
            })?;
            if file.staged == Some(FileStatusKind::Conflicted)
                || file.unstaged == Some(FileStatusKind::Conflicted)
            {
                return Err(failure(format!(
                    "Resolve the conflict in {} before shelving it.",
                    path.display()
                )));
            }
            if file.staged == Some(FileStatusKind::Deleted) && file.worktree.is_some() {
                // Git compares only files in the index with `HEAD`.
                return Err(failure(format!(
                    "{} is staged for deletion but still in the folder. Unstage the deletion or move the file away before shelving it.",
                    path.display()
                )));
            }
            let untracked =
                file.staged.is_none() && file.unstaged == Some(FileStatusKind::Untracked);
            let (status, in_head) = if untracked {
                (ShelfFileStatus::Untracked, false)
            } else if file.rename_from.is_some() {
                (ShelfFileStatus::Renamed, false)
            } else if file.staged == Some(FileStatusKind::Added)
                || file.unstaged == Some(FileStatusKind::Added)
            {
                (ShelfFileStatus::Added, false)
            } else if file.worktree.is_none() {
                (ShelfFileStatus::Deleted, true)
            } else {
                (ShelfFileStatus::Modified, true)
            };
            if let Some(old) = &file.rename_from
                && request.paths.contains(old)
            {
                return Err(failure(format!(
                    "{} is shelved with its rename to {}; select only the new path.",
                    old.display(),
                    path.display()
                )));
            }
            plan.push(Planned {
                file: ShelfFile {
                    status,
                    patch: PatchName::numbered(n),
                    path: path.clone(),
                    old_path: file.rename_from.clone(),
                },
                in_head,
            });
        }
        Ok(plan)
    }

    /// A patch of a file under a content filter holds what Git stores, such
    /// as an LFS pointer, and applying it would write that into the folder.
    fn refuse_filtered(&self, plan: &[Planned]) -> Result<()> {
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["check-attr", "-z", "filter", "--"]);
        for planned in plan {
            cmd.arg(&planned.file.path);
            if let Some(old) = &planned.file.old_path {
                cmd.arg(old);
            }
        }
        let output = run_git_capture(cmd, "git check-attr filter")?;
        let fields: Vec<&str> = output.split('\0').collect();
        for record in fields.chunks(3) {
            if let [path, _, value] = record
                && !matches!(*value, "unspecified" | "unset" | "")
            {
                return Err(failure(format!(
                    "{path} goes through the “{value}” filter (Git LFS, git-annex or similar). The shelf cannot save such files yet."
                )));
            }
        }
        Ok(())
    }

    /// Refuses files that have a version the patches do not hold and that
    /// putting the folder back to `HEAD` would erase.
    fn refuse_unsaved_versions(
        &self,
        head: &CommitId,
        plan: &[Planned],
        files: &std::collections::BTreeMap<PathBuf, StashFile>,
    ) -> Result<()> {
        for planned in plan {
            let file = &planned.file;
            if let Some(old) = &file.old_path
                && self.is_another_file(old, &file.path)
            {
                return Err(failure(format!(
                    "{} is in the folder again, and shelving its rename to {} would overwrite it. Move it away first.",
                    old.display(),
                    file.path.display()
                )));
            }
            if !files
                .get(&file.path)
                .is_some_and(|file| file.staged.is_some() && file.unstaged.is_some())
            {
                continue;
            }
            let mut staged = self.changed_lines_cmd();
            staged
                .args(["--cached", "--find-renames"])
                .arg(head.0.as_ref());
            push_literal_paths(
                &mut staged,
                std::iter::once(&file.path).chain(&file.old_path),
            );
            let mut unstaged = self.changed_lines_cmd();
            push_literal_paths(&mut unstaged, [&file.path]);
            if staged::staged_change_is_gone(
                &run_git_capture_bytes(staged, "git diff --cached")?,
                &run_git_capture_bytes(unstaged, "git diff")?,
            ) {
                return Err(failure(format!(
                    "{} has staged changes that were changed again in the folder. The shelf saves only the version in the folder. Commit or unstage them first, or check “Keep local changes”.",
                    file.path.display()
                )));
            }
        }
        Ok(())
    }

    /// Whether `old` exists apart from `new`. Where names ignore case, both
    /// can name one file.
    fn is_another_file(&self, old: &Path, new: &Path) -> bool {
        let (old, new) = (self.spec.workdir.join(old), self.spec.workdir.join(new));
        fs::symlink_metadata(&old).is_ok_and(|meta| {
            meta.is_symlink() || !same_file::is_same_file(&old, &new).unwrap_or_default()
        })
    }

    fn changed_lines_cmd(&self) -> Command {
        let mut cmd = self.git_index_write_cmd();
        cmd.args([
            "diff",
            "--unified=0",
            "--inter-hunk-context=0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ]);
        cmd
    }

    fn diff_cmd(&self) -> Command {
        let mut cmd = self.git_index_write_cmd();
        cmd.args([
            "-c",
            "diff.suppressBlankEmpty=false",
            "-c",
            "core.quotePath=false",
            "diff",
            "--binary",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--full-index",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ]);
        cmd
    }

    fn file_patch(&self, head: &CommitId, planned: &Planned) -> Result<Vec<u8>> {
        let file = &planned.file;
        if file.status == ShelfFileStatus::Untracked {
            let mut cmd = self.diff_cmd();
            cmd.args(["--no-index", "--", "/dev/null"]).arg(&file.path);
            let output = run_git_raw_output(cmd, "git diff --no-index")?;
            // Exit code 1 means the files differ, which is the point.
            if output.status.code() != Some(1) || output.stdout.is_empty() {
                return Err(failure(format!(
                    "Could not save {}: {}",
                    file.path.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
            return Ok(output.stdout);
        }
        let mut cmd = self.diff_cmd();
        cmd.arg(head.0.as_ref());
        push_literal_paths(&mut cmd, std::iter::once(&file.path).chain(&file.old_path));
        let output = run_git_raw_output(cmd, "git diff")?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(failure(format!(
                "Could not save {}: {}",
                file.path.display(),
                if output.stdout.is_empty() && output.status.success() {
                    "it no longer differs from HEAD".into()
                } else {
                    String::from_utf8_lossy(&output.stderr).trim().to_owned()
                }
            )));
        }
        Ok(output.stdout)
    }

    fn remove_shelved(&self, head: &CommitId, plan: &[Planned]) -> Result<()> {
        let restore = |path: &Path| -> Result<()> {
            let mut cmd = self.git_index_write_cmd();
            cmd.args(["restore", "--staged", "--worktree"])
                .arg(format!("--source={}", head.0));
            push_literal_paths(&mut cmd, [path]);
            run_git_simple(cmd, "git restore")
        };
        let remove = |path: &Path| -> Result<()> {
            let mut cmd = self.git_index_write_cmd();
            cmd.args(["rm", "--force", "--quiet", "--ignore-unmatch"]);
            push_literal_paths(&mut cmd, [path]);
            run_git_simple(cmd, "git rm")?;
            // `git rm` leaves a file it no longer tracks; remove that too.
            remove_worktree_file(&self.spec.workdir, path)
        };
        for planned in plan {
            let file = &planned.file;
            match file.status {
                ShelfFileStatus::Untracked => remove_worktree_file(&self.spec.workdir, &file.path)?,
                ShelfFileStatus::Added => remove(&file.path)?,
                ShelfFileStatus::Renamed => {
                    remove(&file.path)?;
                    if let Some(old) = &file.old_path {
                        restore(old)?;
                    }
                }
                ShelfFileStatus::Modified | ShelfFileStatus::Deleted => {
                    debug_assert!(planned.in_head);
                    restore(&file.path)?
                }
            }
        }
        Ok(())
    }

    pub(super) fn shelf_restore_impl(
        &self,
        id: &ShelfId,
        paths: Option<&[PathBuf]>,
        keep: bool,
    ) -> Result<ShelfRestoreOutcome> {
        let entry = self.read_entry(id)?;
        let dir = self.entry_dir(id)?;
        let chosen: Vec<&ShelfFile> = match paths {
            None => entry.files.iter().collect(),
            Some(paths) => {
                let chosen: Vec<_> = entry
                    .files
                    .iter()
                    .filter(|file| paths.contains(&file.path))
                    .collect();
                if chosen.len() != paths.len() {
                    return Err(failure("A selected file is not in this shelf entry."));
                }
                chosen
            }
        };
        if chosen.is_empty() {
            return Err(failure("Select at least one file to unshelve."));
        }
        let mut patch = Vec::new();
        for file in &chosen {
            patch.extend(fs::read(dir.join(file.patch.as_str()))?);
        }
        let full = chosen.len() == entry.files.len();

        // A clean apply leaves the changes unstaged, as most of them were.
        let mut plain = self.git_workdir_cmd();
        plain.args(["apply", "--whitespace=nowarn", "-"]);
        let applied = run_git_with_stdin_capture(
            plain,
            patch.clone(),
            "git apply",
            git_command_timeout(),
            None,
        );
        let conflicted = match applied {
            Ok(_) => Vec::new(),
            Err(_) => self.apply_three_way(patch)?,
        };
        let entry_kept = keep || !full || !conflicted.is_empty();
        if !entry_kept {
            fs::remove_dir_all(&dir)?;
        }
        Ok(ShelfRestoreOutcome {
            conflicted,
            entry_kept,
        })
    }

    /// Falls back to a three-way merge where lines moved. Returns the files
    /// left with conflict markers.
    fn apply_three_way(&self, patch: Vec<u8>) -> Result<Vec<PathBuf>> {
        let mut cmd = self.git_index_write_cmd();
        cmd.args(["apply", "--3way", "--whitespace=nowarn", "-"]);
        match run_git_with_stdin_capture(
            cmd,
            patch,
            "git apply --3way",
            git_command_timeout(),
            None,
        ) {
            Ok(_) => Ok(Vec::new()),
            Err(error) => {
                let conflicted = self.shelf_conflicted_paths()?;
                if conflicted.is_empty() {
                    Err(failure(format!(
                        "The shelved changes do not apply here. The entry stays on the shelf. {error}"
                    )))
                } else {
                    Ok(conflicted)
                }
            }
        }
    }

    fn shelf_conflicted_paths(&self) -> Result<Vec<PathBuf>> {
        let mut cmd = self.git_index_write_cmd();
        cmd.args(["diff", "--name-only", "--diff-filter=U", "-z"]);
        Ok(run_git_capture(cmd, "git diff --diff-filter=U")?
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect())
    }

    pub(super) fn shelf_delete_impl(&self, id: &ShelfId) -> Result<()> {
        let dir = self.entry_dir(id)?;
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}

fn remove_worktree_file(root: &Path, path: &Path) -> Result<()> {
    let path = gitcomet_core::path_utils::validated_repo_relative_path(path)?;
    match fs::remove_file(root.join(&path)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    // Behavior is covered by tests/integration/shelf.rs.
}
