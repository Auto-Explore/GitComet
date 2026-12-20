mod partition;

use crate::domain::{CommitId, DiffArea, DiffTarget, FileStatusKind};
use crate::patch_action::{DiffActionSnapshot, SourceLineSelection};
use crate::services::{CancellationToken, GitRepository, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashSnapshot {
    pub head: CommitId,
    pub files: BTreeMap<PathBuf, StashFile>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashBlob {
    pub mode: u32,
    pub id: Arc<str>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StashFile {
    pub staged: Option<FileStatusKind>,
    pub unstaged: Option<FileStatusKind>,
    pub rename_from: Option<PathBuf>,
    pub index: Option<StashBlob>,
    pub worktree: Option<StashBlob>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashRequest {
    pub message: String,
    pub snapshot: Arc<StashSnapshot>,
    pub selected: BTreeMap<PathBuf, StashSelection>,
}

/// Ticked changes for a commit that leaves the rest of the staging area
/// alone. It uses the selective stash's snapshot and per-file selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitSelection {
    pub snapshot: Arc<StashSnapshot>,
    pub selected: BTreeMap<PathBuf, StashSelection>,
}

impl CommitSelection {
    /// The same choice as a stash request, which shares its checks.
    pub fn as_stash_request(&self) -> StashRequest {
        StashRequest {
            message: String::new(),
            snapshot: Arc::clone(&self.snapshot),
            selected: self.selected.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StashOutcome {
    Created,
    CleanupIncomplete { stash: CommitId, detail: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StashSelection {
    Whole,
    Partial {
        diff: Arc<StashDiff>,
        lines: StashLines,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashDiff {
    pub staged: Option<DiffActionSnapshot>,
    pub unstaged: Option<DiffActionSnapshot>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StashLines {
    pub staged: SourceLineSelection,
    pub unstaged: SourceLineSelection,
}

impl StashLines {
    pub fn area(&self, area: DiffArea) -> &SourceLineSelection {
        match area {
            DiffArea::Staged => &self.staged,
            DiffArea::Unstaged => &self.unstaged,
        }
    }

    pub fn area_mut(&mut self, area: DiffArea) -> &mut SourceLineSelection {
        match area {
            DiffArea::Staged => &mut self.staged,
            DiffArea::Unstaged => &mut self.unstaged,
        }
    }
}

impl StashFile {
    pub fn supports_lines(&self) -> bool {
        !matches!(
            self.unstaged,
            Some(FileStatusKind::Untracked | FileStatusKind::Renamed)
        ) && self.staged != Some(FileStatusKind::Renamed)
            && self
                .index
                .iter()
                .chain(&self.worktree)
                .all(|blob| matches!(blob.mode, 0o100644 | 0o100755))
    }
}

impl StashDiff {
    pub fn load(
        repo: &dyn GitRepository,
        path: &Path,
        file: &StashFile,
        cancellation: &CancellationToken,
    ) -> Result<Self> {
        let load = |area| {
            repo.diff_action_snapshot(
                &DiffTarget::working_tree(path.to_path_buf(), area),
                cancellation,
            )
        };
        Ok(Self {
            staged: file.staged.map(|_| load(DiffArea::Staged)).transpose()?,
            unstaged: file
                .unstaged
                .map(|_| load(DiffArea::Unstaged))
                .transpose()?,
        })
    }

    pub fn area(&self, area: DiffArea) -> Option<&DiffActionSnapshot> {
        match area {
            DiffArea::Staged => self.staged.as_ref(),
            DiffArea::Unstaged => self.unstaged.as_ref(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum StashSplitError {
    #[error("Select the staged addition and unstaged removal at index line {0} together.")]
    Overlap(u32),
    #[error("Select staged removal {old} and the matching unstaged addition {new} together.")]
    Reintroduced { old: u32, new: u32 },
    #[error("Select the changes to the final newline together.")]
    FinalNewline,
    #[error("This change can only be stashed as a whole file.")]
    WholeFile,
    #[error(transparent)]
    Patch(#[from] crate::patch_action::PatchActionError),
}

#[derive(Debug, Eq, PartialEq)]
pub struct StashVersion {
    pub index: Option<String>,
    pub worktree: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct StashSplit {
    pub saved: StashVersion,
    pub remaining: StashVersion,
}

#[cfg(test)]
mod tests;
