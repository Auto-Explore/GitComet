//! Rewording and squashing through `git history`, which rewrites commits and
//! moves the branch without a checkout: the index and the files stay as they
//! are, and a failure changes nothing. Git calls the command experimental and
//! it leaves out some of what a rebase does, so both callers keep the rebase
//! behind it.

use super::GixRepo;
use super::history::{gix_head_id_or_none, peel_commit};
use crate::util::{command_output, git_command_failed_error, run_git_raw_output};
use gitcomet_core::domain::{CommitId, short_commit_id};
use gitcomet_core::process::{GitVersion, current_git_runtime};
use gitcomet_core::services::{
    CommandOutput, InteractiveRebaseAction, InteractiveRebaseEntry, Result,
};
use gitcomet_core::text_utils::shell_single_quote;
use std::io::Write as _;
use std::path::Path;

/// The hooks a rebase runs that can refuse or change what it writes, or that
/// follow the commits it replaces. `git history` runs none of them. It skips
/// `post-commit` and `post-checkout` too, which Git LFS installs everywhere
/// for files a rewrite in place leaves alone.
const REBASE_HOOKS: [&str; 5] = [
    "pre-rebase",
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-rewrite",
];

/// Git's exit code for arguments a command does not take.
const USAGE_ERROR: i32 = 129;

impl GixRepo {
    pub(super) fn can_reword_in_place_impl(&self, commit_id: &CommitId) -> bool {
        let repo = self.repo();
        super::object_id_from_commit_id(commit_id, repo.object_hash())
            .and_then(|id| repo.find_commit(id).ok())
            .is_some_and(|commit| self.rewords_in_place(&repo, &commit))
    }

    /// Whether `git history` gives `commit` a new message as a rebase would.
    fn rewords_in_place(&self, repo: &gix::Repository, commit: &gix::Commit<'_>) -> bool {
        self.git_history_replaces_rebase(GitVersion::HISTORY_REWORD)
            && keeps_author_and_parents(repo, commit)
    }

    /// Whether `git history`, which Git has the needed part of since `since`,
    /// writes the commits here that a rebase would.
    fn git_history_replaces_rebase(&self, since: GitVersion) -> bool {
        let Some(version) = current_git_runtime()
            .version()
            .filter(|version| *version >= since)
        else {
            return false;
        };
        let Ok(repo) = self.repo_with_current_config() else {
            return false;
        };
        let config = repo.config_snapshot();
        let signs_like_rebase = version >= GitVersion::HISTORY_SQUASH
            || !config.boolean("commit.gpgSign").unwrap_or(false);
        // It never copies notes, and always tidies the message.
        signs_like_rebase
            && config.string("notes.rewriteRef").is_none()
            && std::env::var_os("GIT_NOTES_REWRITE_REF").is_none()
            && config
                .string("commit.cleanup")
                .is_none_or(|mode| mode.as_slice() != b"verbatim")
            && !super::hooks::runs_any_hook(&repo, &REBASE_HOOKS)
    }

    /// Rewords `commit`, which HEAD descends from without a merge in between.
    /// `None` leaves it to a rebase.
    pub(super) fn reword_in_place(
        &self,
        repo: &gix::Repository,
        commit: &gix::Commit<'_>,
        message: &str,
    ) -> Result<Option<CommandOutput>> {
        if !self.rewords_in_place(repo, commit) {
            return Ok(None);
        }
        let id = commit.id.to_string();
        let label = format!("git history reword {}", short_commit_id(&id));
        self.run_git_history(["reword", &id], &label, message)
    }

    /// Carries out a rebase plan that only squashes neighbouring commits. `None`
    /// leaves the plan to a rebase, also after a failure: nothing has changed
    /// then, and the rebase takes commits `git history` refuses and pauses for
    /// a signing passphrase, where the prompt's retry continues. That rebase
    /// does not start beside uncommitted changes, so a squash that has to ask
    /// for the passphrase still needs a clean working tree.
    pub(super) fn squash_in_place(
        &self,
        base: &str,
        entries: &[InteractiveRebaseEntry],
    ) -> Option<CommandOutput> {
        let (folded, message) = squash_only_plan(entries)?;
        if !self.git_history_replaces_rebase(GitVersion::HISTORY_SQUASH)
            || self.operation_in_progress_label().ok()?.is_some()
        {
            return None;
        }

        // The plan must be the branch as it is now, on the base it has now.
        // Git gets the commits found here, not the plan's names for them.
        let repo = self.reopen_repo().ok()?;
        let base = peel_commit(&repo, base).ok()?.id;
        let mut parent = base;
        let mut tip = base;
        for (index, entry) in entries.iter().enumerate() {
            let commit = peel_commit(&repo, &entry.commit_id).ok()?;
            let mut parents = commit.parent_ids().map(|id| id.detach());
            if (parents.next(), parents.next()) != (Some(parent), None)
                || (parent == base && !keeps_author_and_parents(&repo, &commit))
            {
                return None;
            }
            parent = commit.id;
            if index == folded {
                tip = parent;
            }
        }
        if gix_head_id_or_none(&repo).ok()? != Some(parent) {
            return None;
        }

        let (base, tip) = (base.to_string(), tip.to_string());
        let label = format!(
            "git history squash {}..{}",
            short_commit_id(&base),
            short_commit_id(&tip)
        );
        self.run_git_history(["squash", &format!("{base}..{tip}")], &label, message)
            .ok()
            .flatten()
    }

    /// Runs `git history <subcommand> <revision>` with `message` for the commit
    /// it rewrites. Only HEAD's branch moves, as in a rebase, and no other
    /// branch that contains the commit. `None` when this Git takes other
    /// arguments, as an experimental command's may change.
    fn run_git_history(
        &self,
        [subcommand, revision]: [&str; 2],
        label: &str,
        message: &str,
    ) -> Result<Option<CommandOutput>> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(message.as_bytes())?;
        let file = file.into_temp_path();

        let mut cmd = self.git_message_cmd(message)?;
        cmd.env("GIT_EDITOR", copying_editor(&file))
            // The message is UTF-8. A configured legacy encoding would label
            // it as its own.
            .args(["-c", "i18n.commitEncoding=UTF-8"])
            .args(["history", subcommand, "--update-refs=head", revision]);
        let output = run_git_raw_output(cmd, label)?;
        if output.status.success() {
            Ok(Some(command_output(label, &output)))
        } else if output.status.code() == Some(USAGE_ERROR) {
            Ok(None)
        } else {
            Err(git_command_failed_error(label, output))
        }
    }
}

/// Whether `git history` can give the rewritten `commit` its author and
/// parents. It copies the author's bytes and drops the encoding they are in,
/// and it takes a shallow clone's oldest commit for a root, which would cut
/// the branch off from its remote.
fn keeps_author_and_parents(repo: &gix::Repository, commit: &gix::Commit<'_>) -> bool {
    commit
        .decode()
        .is_ok_and(|commit| commit.encoding.is_none())
        && super::log::shallow_snapshot(repo)
            .is_ok_and(|shallow| shallow.0.binary_search(&commit.id).is_err())
}

/// How many of the commits after its first one a plan squashes into it, and the
/// message that one gets, when the plan does nothing else.
fn squash_only_plan(entries: &[InteractiveRebaseEntry]) -> Option<(usize, &str)> {
    let (first, rest) = entries.split_first()?;
    let message = first.new_message.as_deref()?;
    let folded = rest
        .iter()
        .take_while(|entry| entry.action == InteractiveRebaseAction::Fixup)
        .count();
    (first.action == InteractiveRebaseAction::Reword
        && folded > 0
        && rest[folded..]
            .iter()
            .all(|entry| entry.action == InteractiveRebaseAction::Pick))
    .then_some((folded, message))
}

/// A `GIT_EDITOR` that replaces the file Git opens with the one at `path`. Git
/// hands it to `sh` on every platform.
fn copying_editor(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    };
    format!("cp {}", shell_single_quote(&path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use InteractiveRebaseAction::{Drop, Fixup, Pick, Reword, Squash};

    #[test]
    fn only_a_squash_of_the_oldest_commits_is_a_squash_plan() {
        let plan = |actions: &[InteractiveRebaseAction]| -> Vec<InteractiveRebaseEntry> {
            actions
                .iter()
                .enumerate()
                .map(|(index, action)| InteractiveRebaseEntry {
                    action: *action,
                    commit_id: index.to_string(),
                    summary: String::new(),
                    message: String::new(),
                    new_message: (*action == Reword).then(|| "New".into()),
                })
                .collect()
        };
        for (actions, folded) in [
            (vec![Reword, Fixup], Some(1)),
            (vec![Reword, Fixup, Fixup, Pick, Pick], Some(2)),
            (vec![], None),
            (vec![Reword], None),
            (vec![Reword, Pick], None),
            (vec![Pick, Fixup], None),
            (vec![Pick, Reword, Fixup], None),
            (vec![Reword, Squash], None),
            (vec![Reword, Fixup, Pick, Fixup], None),
            (vec![Reword, Fixup, Reword], None),
            (vec![Reword, Fixup, Drop], None),
        ] {
            let plan = plan(&actions);
            assert_eq!(
                squash_only_plan(&plan),
                folded.map(|folded| (folded, "New")),
                "{actions:?}"
            );
        }
    }
}
