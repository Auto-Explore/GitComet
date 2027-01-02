//! Bringing the main worktree's branch into a linked worktree. Every check
//! runs again before the update, which only ever runs Git inside the linked
//! worktree, so the main worktree is never checked out, reset or moved.

use super::GixRepo;
use crate::util::{
    git_command_failed_error, git_index_write_cmd_for, git_workdir_cmd_for,
    push_display_diff_flags, run_git_capture, run_git_raw_output,
};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::worktree_update::{
    INCOMING_LIMIT, IncomingCommit, WORKTREE_MOVED, WorktreeUpdate, WorktreeUpdateOutcome,
    WorktreeUpdatePreview, WorktreeUpdateStrategy,
};
use std::path::{Path, PathBuf};

fn refused(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

/// The operation a worktree's Git directory says is in progress.
fn operation_in_progress(git_dir: &Path) -> Option<&'static str> {
    [
        ("rebase-merge", "A rebase"),
        ("rebase-apply", "A rebase"),
        ("MERGE_HEAD", "A merge"),
        ("CHERRY_PICK_HEAD", "A cherry-pick"),
        ("REVERT_HEAD", "A revert"),
    ]
    .into_iter()
    .find(|(marker, _)| git_dir.join(marker).exists())
    .map(|(_, operation)| operation)
}

impl GixRepo {
    /// The main worktree and the linked one at `path`.
    fn main_and_linked(&self, path: &Path) -> Result<(Worktree, Worktree)> {
        let mut worktrees = self.list_worktrees_impl()?.into_iter();
        let main = worktrees
            .next()
            .ok_or_else(|| refused("This repository lists no worktrees."))?;
        let wanted = canonicalize_or_original(path.to_path_buf());
        if canonicalize_or_original(main.path.clone()) == wanted {
            return Err(refused("This is the main worktree."));
        }
        let linked = worktrees
            .find(|worktree| canonicalize_or_original(worktree.path.clone()) == wanted)
            .ok_or_else(|| {
                refused(format!(
                    "{} is not a worktree of this repository.",
                    path.display()
                ))
            })?;
        if linked.missing {
            return Err(refused("The worktree folder is missing."));
        }
        Ok((main, linked))
    }

    fn worktree_git_dir(path: &Path) -> Result<PathBuf> {
        let mut cmd = git_workdir_cmd_for(path);
        cmd.args(["rev-parse", "--absolute-git-dir"]);
        Ok(PathBuf::from(
            run_git_capture(cmd, "git rev-parse --absolute-git-dir")?.trim(),
        ))
    }

    /// Why the worktree cannot be updated now, while its counts still show.
    fn update_blocker(path: &Path, git_dir: &Path) -> Result<Option<String>> {
        if let Some(operation) = operation_in_progress(git_dir) {
            return Ok(Some(format!(
                "{operation} is in progress in this worktree. Finish or abort it first."
            )));
        }
        let mut cmd = git_workdir_cmd_for(path);
        push_display_diff_flags(&mut cmd);
        cmd.args(["diff", "--name-only", "--diff-filter=U"]);
        let unmerged = run_git_capture(cmd, "git diff --diff-filter=U")?;
        Ok((!unmerged.trim().is_empty())
            .then(|| "This worktree has unmerged files. Resolve them first.".to_owned()))
    }

    fn incoming_commits(&self, head: &CommitId, base: &CommitId) -> Result<Vec<IncomingCommit>> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("log")
            .arg("--format=%H%x1f%s")
            .arg(format!("--max-count={INCOMING_LIMIT}"))
            .arg(format!("{head}..{base}"))
            .arg("--");
        Ok(run_git_capture(cmd, "git log incoming commits")?
            .lines()
            .filter_map(|line| line.split_once('\u{1f}'))
            .map(|(id, summary)| IncomingCommit {
                id: CommitId(id.into()),
                summary: summary.to_owned(),
            })
            .collect())
    }

    fn dirty_files(path: &Path) -> Result<usize> {
        let mut cmd = git_workdir_cmd_for(path);
        cmd.args(["status", "--porcelain=v1", "--untracked-files=all"]);
        Ok(run_git_capture(cmd, "git status --porcelain")?
            .lines()
            .filter(|line| !line.is_empty())
            .count())
    }

    fn has_upstream(&self, branch: &str) -> bool {
        let mut cmd = self.git_workdir_cmd();
        cmd.args([
            "rev-parse",
            "--verify",
            "--quiet",
            "--symbolic-full-name",
            "--end-of-options",
        ])
        // `@{upstream}` takes a branch name: Git finds none for a full ref.
        .arg(format!("{branch}@{{upstream}}"));
        run_git_capture(cmd, "git rev-parse upstream").is_ok_and(|name| !name.trim().is_empty())
    }

    pub(super) fn preview_worktree_update_impl(
        &self,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<WorktreeUpdatePreview> {
        let (main, linked) = self.main_and_linked(path)?;
        let base_branch = main.branch.ok_or_else(|| {
            refused("The main worktree has no branch checked out to update from.")
        })?;
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["rev-parse", "--verify", "--end-of-options"])
            .arg(format!("refs/heads/{base_branch}^{{commit}}"));
        let base = CommitId(run_git_capture(cmd, "git rev-parse base")?.trim().into());
        let head = linked
            .head
            .ok_or_else(|| refused("This worktree has no commits yet."))?;
        let divergence = self.ref_divergence_impl(&head, &base, cancellation)?;
        let git_dir = Self::worktree_git_dir(&linked.path)?;
        let mut blocker = Self::update_blocker(&linked.path, &git_dir)?;
        if linked.branch.as_deref() == Some(base_branch.as_str()) {
            blocker = Some("This worktree has the main worktree's branch checked out.".into());
        }
        cancellation.check_cancelled()?;
        Ok(WorktreeUpdatePreview {
            incoming: self.incoming_commits(&head, &base)?,
            dirty_files: Self::dirty_files(&linked.path)?,
            has_upstream: linked
                .branch
                .as_deref()
                .is_some_and(|branch| self.has_upstream(branch)),
            path: linked.path,
            head,
            branch: linked.branch,
            base,
            base_branch,
            ahead: divergence.ahead,
            behind: divergence.behind,
            blocker,
        })
    }

    pub(super) fn update_worktree_impl(
        &self,
        update: &WorktreeUpdate,
        cancellation: &CancellationToken,
    ) -> Result<WorktreeUpdateOutcome> {
        let preview = self.preview_worktree_update_impl(&update.path, cancellation)?;
        if preview.head != update.expected_head || preview.base != update.base {
            return Err(refused(WORKTREE_MOVED));
        }
        if preview.behind == 0 && preview.blocker.is_none() {
            return Ok(WorktreeUpdateOutcome::UpToDate);
        }
        if let Some(refusal) = preview.refusal(update.strategy) {
            return Err(refused(refusal));
        }
        let autostash = update.autostash && preview.dirty_files > 0;
        let mut cmd = git_index_write_cmd_for(&preview.path);
        // The outcome is read from Git's English messages.
        cmd.env("LC_ALL", "C");
        // Per-branch merge options could silently turn a merge or a
        // fast-forward into a squash, which leaves the branch where it was.
        if let Some(branch) = &preview.branch {
            cmd.arg("-c").arg(format!("branch.{branch}.mergeoptions="));
        }
        let base = preview.base.as_ref();
        let strategy = match update.strategy {
            // `merge --ff-only` cannot stash; with no own commits a rebase
            // gives the same result.
            WorktreeUpdateStrategy::FastForward if !autostash => {
                cmd.args(["merge", "--ff-only", base]);
                WorktreeUpdateStrategy::FastForward
            }
            WorktreeUpdateStrategy::FastForward | WorktreeUpdateStrategy::Rebase => {
                cmd.arg("rebase");
                if autostash {
                    cmd.arg("--autostash");
                }
                cmd.arg(base);
                update.strategy
            }
            WorktreeUpdateStrategy::Merge => {
                cmd.args(["merge", "--no-edit", "-m"])
                    .arg(format!("Merge branch '{}'", preview.base_branch));
                if autostash {
                    cmd.arg("--autostash");
                }
                cmd.arg(base);
                update.strategy
            }
        };
        let label = format!(
            "update worktree {} from {}",
            preview.label(),
            preview.base_branch
        );
        let output = run_git_raw_output(cmd, &label)?;
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .to_ascii_lowercase();
        if output.status.success() {
            return Ok(if text.contains("autostash") && text.contains("conflict") {
                WorktreeUpdateOutcome::StashConflict
            } else {
                match strategy {
                    WorktreeUpdateStrategy::FastForward => WorktreeUpdateOutcome::FastForwarded,
                    WorktreeUpdateStrategy::Rebase => WorktreeUpdateOutcome::Rebased,
                    WorktreeUpdateStrategy::Merge => WorktreeUpdateOutcome::Merged,
                }
            });
        }
        let git_dir = Self::worktree_git_dir(&preview.path)?;
        match operation_in_progress(&git_dir) {
            Some("A rebase") => Ok(WorktreeUpdateOutcome::RebaseConflict),
            Some("A merge") => Ok(WorktreeUpdateOutcome::MergeConflict),
            _ => Err(git_command_failed_error(&label, output)),
        }
    }
}
