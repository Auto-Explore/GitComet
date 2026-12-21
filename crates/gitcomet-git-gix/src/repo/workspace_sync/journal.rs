use super::super::bare_lifecycle::{HeldFileLock, coordination_path, lock_named};
use super::{GixRepo, blocked, checkout};
use crate::util::{git_workdir_cmd_for, push_read_only_diff_flags, run_git_capture_bytes};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::workspace_sync::BranchSyncPlan;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

mod recovery;
#[cfg(test)]
mod tests;

pub(super) struct Storage {
    path: PathBuf,
    _lock: HeldFileLock,
}

impl Storage {
    pub fn open(common: &Path) -> Result<Self> {
        let root = coordination_path(common)?;
        let lock = lock_named(&root.with_extension("sync.lock"), |file| {
            file.try_lock().map_err(|error| match error {
                std::fs::TryLockError::WouldBlock => {
                    blocked("This repository is already synchronizing.")
                }
                std::fs::TryLockError::Error(error) => error.into(),
            })
        })?;
        Ok(Self {
            path: root.with_extension("sync.json"),
            _lock: lock,
        })
    }

    pub fn require_clear(&self) -> Result<()> {
        if self.path.try_exists()? {
            return Err(blocked(
                "An interrupted update needs recovery. Preview again.",
            ));
        }
        Ok(())
    }

    pub fn record(&self, journal: &Journal) -> Result<()> {
        let data = serde_json::to_vec(journal)
            .map_err(|error| blocked(format!("Could not record worktree paths. {error}")))?;
        let parent = self.path.parent().expect("coordination file has a parent");
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(&self.path)
            .map_err(|error| error.error)?;
        self.flush()
    }

    pub fn clear(&self) -> Result<()> {
        fs::remove_file(&self.path)?;
        self.flush()
    }

    fn flush(&self) -> Result<()> {
        #[cfg(unix)]
        File::open(self.path.parent().expect("coordination file has a parent"))?.sync_all()?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    version: u8,
    common: PathBuf,
    branch: String,
    old: String,
    new: String,
    files: Vec<Checkout>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkout {
    path: PathBuf,
    before: String,
    after: String,
}

impl Journal {
    pub fn prepare(handle: &GixRepo, plan: &BranchSyncPlan, new: &CommitId) -> Result<Self> {
        let mut files = Vec::new();
        for path in &plan.worktrees {
            checkout::check_files(path, &plan.local, new, &CancellationToken::new())?;
            files.push(Checkout::predict(handle, path, &plan.local, new)?);
        }
        Ok(Self {
            version: 1,
            common: handle.common_dir_impl(),
            branch: plan.name.clone(),
            old: plan.local.to_string(),
            new: new.to_string(),
            files,
        })
    }

    pub fn write_files(&self, handle: &GixRepo, old: &CommitId, new: &CommitId) -> Result<()> {
        let token = CancellationToken::new();
        for checkout in &self.files {
            checkout.require_index(&checkout.before)?;
            checkout::check_overlap(&checkout.path, old, new, &token)?;
            checkout::require_checkout(handle, &checkout.path, &self.branch)?;
            checkout::read_tree(&checkout.path, old, new, false, &token)?;
            checkout.require_index(&checkout.after)?;
            checkout::check_overlap(&checkout.path, new, old, &token)?;
        }
        Ok(())
    }
}

impl Checkout {
    fn predict(handle: &GixRepo, path: &Path, old: &CommitId, new: &CommitId) -> Result<Self> {
        let repo =
            crate::open::open_worktree_repo_with(path, handle.repo().open_options().permissions)
                .map_err(crate::refs::failure)?;
        let mut temp = tempfile::NamedTempFile::new()?;
        std::io::copy(&mut File::open(repo.index_path())?, temp.as_file_mut())?;
        let temp = temp.into_temp_path();
        let before = index_id(path, Some(&temp))?;
        let mut command = git_workdir_cmd_for(path);
        push_read_only_diff_flags(&mut command);
        command.env("GIT_INDEX_FILE", &temp).args([
            "-c",
            "core.splitIndex=false",
            "read-tree",
            "-i",
            "-m",
            old.as_ref(),
            new.as_ref(),
        ]);
        run_git_capture_bytes(command, "predict the index after fast-forward")?;
        let after = index_id(path, Some(&temp))?;
        Ok(Self {
            path: path.into(),
            before,
            after,
        })
    }

    fn require_index(&self, expected: &str) -> Result<()> {
        if index_id(&self.path, None)? != expected {
            return Err(blocked(format!(
                "The index changed in {}. Inspect the worktree first.",
                self.path.display()
            )));
        }
        Ok(())
    }
}

fn index_id(path: &Path, index: Option<&Path>) -> Result<String> {
    let mut command = git_workdir_cmd_for(path);
    push_read_only_diff_flags(&mut command);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    command.args(["ls-files", "--stage", "-v", "-z"]);
    let contents = run_git_capture_bytes(command, "verify staged files")?;
    digest(&contents)
}

fn digest(contents: &[u8]) -> Result<String> {
    let mut hash = gix::hash::hasher(gix::hash::Kind::Sha256);
    hash.update(contents);
    Ok(hash
        .try_finalize()
        .map_err(crate::refs::failure)?
        .to_string())
}
