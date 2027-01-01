//! Rewording and squashing through `git history`, which rewrites commits
//! without a checkout: the index and the files stay as they are, and a failure
//! changes nothing. Git writes the commits and the branch is moved here. Git
//! calls the command experimental and it leaves out some of what a rebase
//! does, so both callers keep the rebase behind it.

use super::GixRepo;
use super::history::peel_commit;
use super::history_rebase::keep_message_lines;
use crate::refs::HeadState;
use crate::util::{
    command_output, git_command_failed_error, run_git_metadata_output, run_git_raw_output,
};
use gitcomet_core::domain::{CommitId, short_commit_id};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::process::{GitVersion, current_git_runtime};
use gitcomet_core::services::{
    CommandOutput, InteractiveRebaseAction, InteractiveRebaseEntry, Result,
};
use gitcomet_core::text_utils::shell_single_quote;
use gix::bstr::ByteSlice as _;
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

/// What became of a rewrite that `git history` was asked for.
enum Rewrite {
    /// What HEAD was on has the rewritten commits.
    Done(CommandOutput),
    /// Git would move nothing that HEAD is on, or takes other arguments, as an
    /// experimental command's may change.
    Unavailable,
    /// Git refused, and nothing has changed.
    Refused(Error),
}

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
        // `git -c` hands its settings to the Git it starts in this variable,
        // which gix does not read: nothing here says what they are.
        if std::env::var_os("GIT_CONFIG_PARAMETERS").is_some() {
            return false;
        }
        let Ok(repo) = self.repo_with_current_config() else {
            return false;
        };
        let config = repo.config_snapshot();
        // Before Git 2.98 it signs nothing.
        let signs_like_rebase = match config.try_boolean("commit.gpgSign") {
            Ok(None | Some(false)) => true,
            Ok(Some(true)) => version >= GitVersion::HISTORY_SQUASH,
            // Git stops at a value it can't read, so nothing says what it does.
            Err(_) => false,
        };
        // It never copies notes, and always tidies the message.
        signs_like_rebase
            && config.string("notes.rewriteRef").is_none()
            && std::env::var_os("GIT_NOTES_REWRITE_REF").is_none()
            && config
                .string("commit.cleanup")
                .is_none_or(|mode| mode.as_slice() != b"verbatim")
            && !super::hooks::runs_any_hook(&repo, &REBASE_HOOKS)
    }

    /// Whether `git history` signs the commits Git signs here. Before Git 2.98
    /// it signs none, so Git itself has to say that it signs none either: it
    /// reads settings from places gix is not given, such as the file of its
    /// own installation. Anything but a plain no keeps the rebase.
    fn signs_as_git_does(&self) -> bool {
        if current_git_runtime()
            .version()
            .is_some_and(|version| version >= GitVersion::HISTORY_SQUASH)
        {
            return true;
        }
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["config", "--type=bool", "--get", "commit.gpgSign"]);
        run_git_metadata_output(cmd, "git config --get commit.gpgSign").is_ok_and(|output| {
            match output.status.code() {
                Some(0) => output.stdout.trim_ascii() == b"false",
                // Not set.
                Some(1) => true,
                _ => false,
            }
        })
    }

    /// Rewords `commit`, which `head` descends from without a merge in
    /// between. `None` leaves it to a rebase.
    pub(super) fn reword_in_place(
        &self,
        repo: &gix::Repository,
        head: &HeadState,
        commit: &gix::Commit<'_>,
        message: &str,
    ) -> Result<Option<CommandOutput>> {
        if !self.rewords_in_place(repo, commit) || !self.signs_as_git_does() {
            return Ok(None);
        }
        let id = commit.id.to_string();
        let label = format!("git history reword {}", short_commit_id(&id));
        match self.run_git_history(repo, head, ["reword", &id], &label, message)? {
            Rewrite::Done(output) => Ok(Some(output)),
            Rewrite::Unavailable => Ok(None),
            Rewrite::Refused(error) => Err(error),
        }
    }

    /// Carries out a rebase plan that only squashes neighbouring commits. `None`
    /// leaves the plan to a rebase, also after Git refused: nothing has changed
    /// then, and the rebase takes commits `git history` refuses and pauses for
    /// a signing passphrase, where the prompt's retry continues. That rebase
    /// does not start beside uncommitted changes, so a squash that has to ask
    /// for the passphrase still needs a clean working tree.
    pub(super) fn squash_in_place(
        &self,
        base: &str,
        entries: &[InteractiveRebaseEntry],
    ) -> Result<Option<CommandOutput>> {
        let Some((folded, message)) = squash_only_plan(entries) else {
            return Ok(None);
        };
        if !self.git_history_replaces_rebase(GitVersion::HISTORY_SQUASH)
            || !matches!(self.operation_in_progress_label(), Ok(None))
        {
            return Ok(None);
        }
        let Ok(repo) = self.reopen_repo() else {
            return Ok(None);
        };
        let Some((head, base, tip)) = squashed_range(&repo, base, entries, folded) else {
            return Ok(None);
        };

        let (base, tip) = (base.to_string(), tip.to_string());
        let label = format!(
            "git history squash {}..{}",
            short_commit_id(&base),
            short_commit_id(&tip)
        );
        let range = format!("{base}..{tip}");
        Ok(
            match self.run_git_history(&repo, &head, ["squash", &range], &label, message)? {
                Rewrite::Done(output) => Some(output),
                Rewrite::Unavailable | Rewrite::Refused(_) => None,
            },
        )
    }

    /// Has `git history <subcommand> <revision>` write the commits, with
    /// `message` for the one it rewrites, and moves what HEAD was on when
    /// `head` was read: its branch, as a rebase does, and no other branch that
    /// contains the commits.
    ///
    /// Git only gets to say where that would go. Asked to move it, Git looks
    /// HEAD's branch up after the editor and the signing program have run, by
    /// when HEAD can be on another branch at the same commit, and with a tag
    /// named HEAD it moves nothing and reports success.
    fn run_git_history(
        &self,
        repo: &gix::Repository,
        head: &HeadState,
        [subcommand, revision]: [&str; 2],
        label: &str,
        message: &str,
    ) -> Result<Rewrite> {
        let proposal = self.propose_git_history([subcommand, revision], label, message);
        if crate::refs::view(repo)?.head_state()? != *head {
            return Err(Error::new(ErrorKind::Backend(format!(
                "HEAD moved while {label} ran, so no branch was changed"
            ))));
        }
        let output = match proposal {
            Ok(output) if output.status.success() => output,
            Ok(output) if output.status.code() == Some(USAGE_ERROR) => {
                return Ok(Rewrite::Unavailable);
            }
            Ok(output) => return Ok(Rewrite::Refused(git_command_failed_error(label, output))),
            Err(error) => return Ok(Rewrite::Refused(error)),
        };
        let Some(tip) = proposed_tip(&output.stdout, head) else {
            return Ok(Rewrite::Unavailable);
        };
        crate::refs::advance_head(
            repo,
            head,
            tip,
            &format!("{subcommand}: updating {revision}"),
        )?;
        Ok(Rewrite::Done(CommandOutput {
            stdout: String::new(),
            ..command_output(label, &output)
        }))
    }

    /// `git history <subcommand> --dry-run`: the commits are written, and the
    /// output says where Git would move what HEAD is on.
    fn propose_git_history(
        &self,
        [subcommand, revision]: [&str; 2],
        label: &str,
        message: &str,
    ) -> Result<crate::util::GitOutput> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(message.as_bytes())?;
        let file = file.into_temp_path();

        let mut cmd = self.git_workdir_cmd();
        keep_message_lines(&mut cmd, message)?;
        cmd.env("GIT_EDITOR", copying_editor(&file))
            // The message is UTF-8. A configured legacy encoding would label
            // it as its own.
            .args(["-c", "i18n.commitEncoding=UTF-8"])
            .args(["history", subcommand, "--dry-run", "--update-refs=head"])
            .arg(revision);
        run_git_raw_output(cmd, label)
    }
}

/// What a plan squashes, when it is HEAD's branch as it is now, on the base it
/// has now: HEAD, the commit below the plan's, and the newest one the plan
/// folds, the first `folded` after its first. Git gets the commits found here,
/// not the plan's names for them.
fn squashed_range(
    repo: &gix::Repository,
    base: &str,
    entries: &[InteractiveRebaseEntry],
    folded: usize,
) -> Option<(HeadState, gix::ObjectId, gix::ObjectId)> {
    let head = crate::refs::view(repo).ok()?.head_state().ok()?;
    let base = peel_commit(repo, base).ok()?.id;
    let mut parent = base;
    let mut tip = base;
    for (index, entry) in entries.iter().enumerate() {
        let commit = peel_commit(repo, &entry.commit_id).ok()?;
        let mut parents = commit.parent_ids().map(|id| id.detach());
        if (parents.next(), parents.next()) != (Some(parent), None)
            || (parent == base && !keeps_author_and_parents(repo, &commit))
        {
            return None;
        }
        parent = commit.id;
        if index == folded {
            tip = parent;
        }
    }
    (head.id() == Some(parent)).then_some((head, base, tip))
}

/// The commit `git history --dry-run` would move what HEAD is on to, when
/// that is all it prints: one `update <ref> <new> <old>`, for HEAD or the
/// branch `head` is on, from the commit `head` is at.
fn proposed_tip(stdout: &[u8], head: &HeadState) -> Option<gix::ObjectId> {
    let mut lines = stdout.lines();
    let mut words = lines.next()?.split(|byte| *byte == b' ');
    let (b"update", name, new, old, None, None) = (
        words.next()?,
        words.next()?,
        words.next()?,
        words.next()?,
        words.next(),
        lines.next(),
    ) else {
        return None;
    };
    let names_head = match head {
        HeadState::Symbolic { name: branch, .. } => name == b"HEAD" || name == branch.as_bstr(),
        HeadState::Detached(_) => name == b"HEAD",
    };
    let old = gix::ObjectId::from_hex(old).ok()?;
    (names_head && head.id() == Some(old))
        .then(|| gix::ObjectId::from_hex(new).ok())
        .flatten()
}

/// Whether `git history` can give the rewritten `commit` its author and
/// parents. It copies the author's bytes and drops the encoding they are in,
/// and it takes a shallow clone's oldest commit for a root, which would cut
/// the branch off from its remote.
fn keeps_author_and_parents(repo: &gix::Repository, commit: &gix::Commit<'_>) -> bool {
    commit
        .decode()
        .is_ok_and(|commit| commit.encoding.is_none())
        && super::log::is_shallow_boundary(repo, &commit.id).is_ok_and(|listed| !listed)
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
    fn only_one_move_of_what_head_was_on_is_taken_from_git() {
        let id = |digit: &str| gix::ObjectId::from_hex(digit.repeat(40).as_bytes()).unwrap();
        let (old, new) = (id("1"), id("2"));
        let branch = HeadState::Symbolic {
            name: "refs/heads/main".try_into().unwrap(),
            id: Some(old),
        };
        let detached = HeadState::Detached(old);
        let unborn = HeadState::Symbolic {
            name: "refs/heads/main".try_into().unwrap(),
            id: None,
        };
        let main = format!("update refs/heads/main {new} {old}\n");
        for (stdout, head, taken) in [
            (main.clone(), &branch, true),
            // What Git prints when it rewrites the newest commit.
            (format!("update HEAD {new} {old}\n"), &branch, true),
            (format!("update HEAD {new} {old}\n"), &detached, true),
            (main.clone(), &detached, false),
            (main.clone(), &unborn, false),
            (
                format!("update refs/heads/other {new} {old}\n"),
                &branch,
                false,
            ),
            (
                format!("update refs/heads/main {new} {new}\n"),
                &branch,
                false,
            ),
            (
                format!("update refs/heads/main {new} head\n"),
                &unborn,
                false,
            ),
            (format!("update refs/heads/main {new}\n"), &branch, false),
            (
                format!("update refs/heads/main {new} {old} {old}\n"),
                &branch,
                false,
            ),
            (format!("delete refs/heads/main {old}\n"), &branch, false),
            (
                format!("{main}update refs/heads/other {new} {old}\n"),
                &branch,
                false,
            ),
            // What Git prints beside a tag named HEAD.
            (String::new(), &branch, false),
        ] {
            assert_eq!(
                proposed_tip(stdout.as_bytes(), head),
                taken.then_some(new),
                "{stdout:?} for {head:?}"
            );
        }
    }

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
