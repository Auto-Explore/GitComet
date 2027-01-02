//! Folding one commit into the one before it, or dropping it.

use super::GixRepo;
use super::history::{gix_head_id_or_none, peel_commit};
use super::history_rebase::{first_parent_distance, rebase_state_matches};
use crate::util::{validate_hex_commit_id, with_shared_git_auth};
use gitcomet_core::domain::{CommitId, short_commit_id};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{
    CheckedOutHead, CommandOutput, CommitRewrite, InteractiveRebaseAction, Result,
};

fn rewrite_error(rewrite: CommitRewrite, message: impl std::fmt::Display) -> Error {
    let verb = match rewrite {
        CommitRewrite::Fold => "fold",
        CommitRewrite::Drop => "drop",
    };
    Error::new(ErrorKind::Backend(format!("{verb}: {message}")))
}

fn tree_id(commit: &gix::Commit<'_>) -> Result<gix::ObjectId> {
    commit.tree_id().map(|id| id.detach()).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "cannot read a commit's tree: {e}"
        )))
    })
}

/// The commit's message, when squashing onto it keeps every byte: the squash
/// passes the author and message to Git as text and writes no encoding header.
fn plain_text_message(commit: &gix::Commit<'_>) -> Option<String> {
    std::str::from_utf8(&commit.data).ok()?;
    if commit.decode().ok()?.encoding.is_some() {
        return None;
    }
    let message = commit.message_raw().ok()?.to_string();
    (!message.trim().is_empty()).then_some(message)
}

impl GixRepo {
    /// One passphrase signs every replayed commit.
    pub(super) fn rewrite_commit_with_output_impl(
        &self,
        commit_id: &CommitId,
        expected_head: &CheckedOutHead,
        rewrite: CommitRewrite,
    ) -> Result<CommandOutput> {
        with_shared_git_auth(|| self.rewrite_commit(commit_id, expected_head, rewrite))
    }

    fn rewrite_commit(
        &self,
        commit_id: &CommitId,
        expected_head: &CheckedOutHead,
        rewrite: CommitRewrite,
    ) -> Result<CommandOutput> {
        validate_hex_commit_id(commit_id)?;
        let repo = self.reopen_repo()?;
        let head = self.head_to_rewrite(&repo, expected_head, rewrite)?;
        let target = peel_commit(&repo, commit_id.as_ref())?;
        let short = short_commit_id(commit_id.as_ref());
        let (distance, parent) = first_parent_distance(&repo, head, target.id, short)?;
        self.refuse_changing_annex_adjustment(target.id)?;
        if rewrite == CommitRewrite::Drop {
            return self.replay_rewritten(head, &target, parent, distance + 1, rewrite);
        }

        self.refuse_changing_annex_adjustment(parent)?;
        let parent_hex = parent.to_string();
        let (_, grandparent) =
            first_parent_distance(&repo, parent, parent, short_commit_id(&parent_hex))?;
        // Git would stop on the empty commit such a fold leaves.
        if tree_id(&target)? == tree_id(&peel_commit(&repo, &grandparent.to_string())?)? {
            return Err(rewrite_error(
                rewrite,
                "together these two commits change nothing; drop both instead",
            ));
        }
        // Squashing touches neither the index nor the files, so uncommitted
        // changes are no obstacle.
        if target.id == head
            && let Some(message) = plain_text_message(&peel_commit(&repo, &parent_hex)?)
        {
            let parent = CommitId(parent_hex.into());
            return self.squash_commits_with_output_impl(&parent, &expected_head.commit, &message);
        }
        self.replay_rewritten(head, &target, grandparent, distance + 2, rewrite)
    }

    /// The live HEAD, when it is the one the user saw and nothing is paused.
    fn head_to_rewrite(
        &self,
        repo: &gix::Repository,
        expected_head: &CheckedOutHead,
        rewrite: CommitRewrite,
    ) -> Result<gix::ObjectId> {
        let head =
            gix_head_id_or_none(repo)?.ok_or_else(|| rewrite_error(rewrite, "HEAD is unborn"))?;
        if !head
            .to_string()
            .eq_ignore_ascii_case(expected_head.commit.as_ref())
        {
            return Err(rewrite_error(
                rewrite,
                "HEAD has moved since you chose the commit, so nothing was changed",
            ));
        }
        if self.current_branch_name()? != expected_head.branch {
            return Err(rewrite_error(
                rewrite,
                "the branch you chose the commit on is not checked out any more, so nothing was changed",
            ));
        }
        if let Some(operation) = self.operation_in_progress_label()? {
            return Err(rewrite_error(
                rewrite,
                format!("{operation} is in progress; finish or abort it first"),
            ));
        }
        Ok(head)
    }

    /// Replays the `length` commits after `base`, with `target` folded or
    /// dropped.
    fn replay_rewritten(
        &self,
        head: gix::ObjectId,
        target: &gix::Commit<'_>,
        base: gix::ObjectId,
        length: usize,
        rewrite: CommitRewrite,
    ) -> Result<CommandOutput> {
        let base = base.to_string();
        let target = target.id.to_string();
        let short = short_commit_id(&target);
        let action = match rewrite {
            CommitRewrite::Fold => InteractiveRebaseAction::Fixup,
            CommitRewrite::Drop => InteractiveRebaseAction::Drop,
        };
        // The plan replaces Git's own, so it must cover the range exactly.
        let mut entries = self.list_commits_for_interactive_rebase_impl(&base)?;
        let mut planned = false;
        for entry in &mut entries {
            entry.action = InteractiveRebaseAction::Pick;
            if entry.commit_id.eq_ignore_ascii_case(&target) {
                entry.action = action;
                planned = true;
            }
        }
        if !planned || entries.len() != length {
            return Err(rewrite_error(
                rewrite,
                format!("the commits after {short} do not form a linear history"),
            ));
        }

        let label = format!(
            "git rebase -i {} ({} {short})",
            short_commit_id(&base),
            action.to_todo_str()
        );
        let result = self.run_planned_rebase(&entries, &base, &label);
        let paused = rebase_state_matches(self.repo().path(), &head.to_string(), &base);
        match result {
            // Only a drop can conflict: a fold leaves every later tree as it is.
            Ok(output) if !paused || rewrite == CommitRewrite::Drop => Ok(output),
            Ok(output) => Err(self.roll_back_rebase(rewrite_error(
                rewrite,
                format!(
                    "the replay stopped before finishing\n{}",
                    output.stderr.trim()
                ),
            ))),
            // A signing stop is rolled back too. The error keeps its auth
            // outcome, and the retry runs the whole rewrite again.
            Err(error) if paused => Err(self.roll_back_rebase(error)),
            Err(error) => Err(error),
        }
    }
}
