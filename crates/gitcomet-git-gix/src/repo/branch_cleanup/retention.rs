use super::GixRepo;
use crate::repo::branch_ops::{direct_tip, validate_branch};
use crate::repo::history_transaction::RefTransaction;
use crate::repo::object_id_from_commit_id;
use crate::repo::porcelain::remove_cleanup_settings;
use crate::repo::worktrees::push_worktree_args;
use crate::util::{run_git_capture_bytes, run_git_with_output_uncancellable};
use gitcomet_core::branch_cleanup::CleanupSelection;
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use rustc_hash::FxHashSet;
use std::process::Command;

fn refused(reason: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(reason.into()))
}

enum Step {
    RemoveWorktree,
    DeleteBranch,
}

pub(super) fn reflog_retained(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    name: &str,
    tip: gix::ObjectId,
) -> Result<bool> {
    const LIMIT: usize = 10_000;
    let lines = refs.reflog(name, Some(LIMIT + 1))?;
    if lines.len() > LIMIT {
        return Ok(false);
    }
    let mut earlier: FxHashSet<_> = lines
        .into_iter()
        .flat_map(|line| [line.previous_oid, line.new_oid])
        .filter(|id| !id.is_null() && *id != tip)
        .collect();
    if name == "HEAD"
        && let Some(original) = refs.find_exact("ORIG_HEAD")?
    {
        let gix::refs::Target::Object(id) = original.target else {
            return Ok(false);
        };
        if id != tip {
            earlier.insert(id);
        }
    }
    if earlier.is_empty() {
        return Ok(true);
    }
    let mut outside = repo
        .rev_walk(earlier)
        .use_commit_graph(false)
        .with_hidden([tip])
        .all()
        .map_err(crate::refs::failure)?;
    Ok(outside.next().is_none())
}

impl GixRepo {
    pub(super) fn cleanup_refs_command(&self) -> Command {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("--no-replace-objects")
            .env("GIT_GRAFT_FILE", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["-c", "core.commitGraph=false"]);
        cmd
    }

    fn retaining_ref(&self, selection: &CleanupSelection<'_>) -> Result<(String, CommitId)> {
        let tip = &selection.target().tip;
        let mut cmd = self.cleanup_refs_command();
        cmd.arg("for-each-ref")
            .arg(format!("--contains={tip}"))
            .args([
                "--format=%(refname)%00%(objectname)%00%(symref)",
                "refs/heads",
                "refs/tags",
            ]);
        let output = run_git_capture_bytes(cmd, "git for-each-ref --contains")?;
        for line in std::str::from_utf8(&output)
            .map_err(crate::refs::failure)?
            .lines()
        {
            let mut fields = line.split('\0');
            let (Some(reference), Some(oid), Some(""), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if let Some(branch) = reference.strip_prefix("refs/heads/") {
                if selection.excludes(branch) {
                    continue;
                }
            } else if !reference.starts_with("refs/tags/") {
                continue;
            }
            gix::refs::FullName::try_from(reference.to_owned()).map_err(crate::refs::failure)?;
            let id = CommitId(oid.into());
            if object_id_from_commit_id(&id, self.repo().object_hash()).is_some() {
                return Ok((reference.to_owned(), id));
            }
        }
        Err(refused(
            "no independent local branch or tag is known to retain its commits",
        ))
    }

    fn prepare_cleanup(
        &self,
        selection: &CleanupSelection<'_>,
        step: Step,
    ) -> Result<RefTransaction> {
        let target = selection.target();
        let (name, tip) = (&target.name, &target.tip);
        validate_branch(name)?;
        let local = format!("refs/heads/{name}");
        let repo = self.reopen_repo()?;
        let changed = || refused("it changed since the list was read");
        if direct_tip(&crate::refs::view(&repo)?, &local)?.as_ref() != Some(tip) {
            return Err(changed());
        }
        let (keeper, kept_tip) = self.retaining_ref(selection)?;
        let (action, expected_worktree) = match step {
            Step::RemoveWorktree => ("verify", target.worktree.as_deref()),
            Step::DeleteBranch => ("delete", None),
        };
        let input = format!("verify {keeper} {kept_tip}\n{action} {local} {tip}\n");
        let transaction = RefTransaction::prepare(self.git_workdir_cmd(), &input)?;
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo)?;
        if direct_tip(&refs, &local)?.as_ref() != Some(tip)
            || direct_tip(&refs, &keeper)?.as_ref() != Some(&kept_tip)
        {
            return Err(changed());
        }
        selection.verify_while_locked(self, &keeper, expected_worktree)?;
        Ok(transaction)
    }

    pub(in crate::repo) fn delete_cleanup_branch_impl(
        &self,
        selection: &CleanupSelection<'_>,
    ) -> Result<Result<()>> {
        let transaction = self.prepare_cleanup(selection, Step::DeleteBranch)?;
        transaction.commit()?;
        Ok(self
            .reopen_repo()
            .and_then(|repo| remove_cleanup_settings(&repo, &selection.target().name)))
    }

    pub(in crate::repo) fn remove_cleanup_worktree_impl(
        &self,
        selection: &CleanupSelection<'_>,
    ) -> Result<()> {
        let target = selection.target();
        let path = target
            .worktree
            .as_deref()
            .ok_or_else(|| refused("no worktree selected"))?;
        let _locks = self.prepare_cleanup(selection, Step::RemoveWorktree)?;
        if let Some(blocker) = self.check_cleanup_worktree_impl(
            &target.name,
            &target.tip,
            path,
            &CancellationToken::new(),
        )? {
            return Err(refused(format!(
                "its worktree at {} {}",
                path.display(),
                blocker.reason()
            )));
        }
        let mut cmd = self.git_workdir_cmd();
        crate::util::disable_fsmonitor(&mut cmd);
        cmd.args(["--no-optional-locks", "-c", "status.showUntrackedFiles=all"]);
        let label = push_worktree_args(&mut cmd, &["remove"], path, None)?;
        if let Err(error) = run_git_with_output_uncancellable(cmd, &label) {
            if path.join(".git").exists()
                && self
                    .branch_worktree_impl(&target.name)
                    .is_ok_and(|holder| holder.as_deref() == Some(path))
            {
                return Err(error);
            }
            return Err(refused(format!(
                "only part of its worktree at {} could be removed: {error}",
                path.display()
            )));
        }
        Ok(())
    }
}
