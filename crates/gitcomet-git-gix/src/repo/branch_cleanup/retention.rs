use super::GixRepo;
use crate::repo::branch_ops::{direct_tip, validate_branch};
use crate::repo::history_transaction::RefTransaction;
use crate::repo::object_id_from_commit_id;
use crate::repo::porcelain::remove_cleanup_settings;
use crate::repo::worktrees::push_worktree_args;
use crate::util::{run_git_capture_bytes, run_git_with_output_uncancellable};
use gitcomet_core::branch_cleanup::BranchCleanupTarget;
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

impl GixRepo {
    pub(super) fn cleanup_refs_command(&self) -> Command {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("--no-replace-objects")
            .env("GIT_GRAFT_FILE", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["-c", "core.commitGraph=false"]);
        cmd
    }

    fn retaining_ref(
        &self,
        name: &str,
        tip: &CommitId,
        excluded: &[String],
    ) -> Result<(String, CommitId)> {
        let mut cmd = self.cleanup_refs_command();
        cmd.arg("for-each-ref")
            .arg(format!("--contains={tip}"))
            .args([
                "--format=%(refname)%00%(objectname)%00%(symref)",
                "refs/heads",
                "refs/tags",
            ]);
        let output = run_git_capture_bytes(cmd, "git for-each-ref --contains")?;
        let excluded: FxHashSet<&str> = excluded.iter().map(String::as_str).collect();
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
                if branch == name || excluded.contains(branch) {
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
        name: &str,
        tip: &CommitId,
        excluded: &[String],
        step: Step,
    ) -> Result<RefTransaction> {
        validate_branch(name)?;
        let local = format!("refs/heads/{name}");
        let repo = self.reopen_repo()?;
        let changed = || refused("the branch or the reference keeping its commits changed");
        if direct_tip(&crate::refs::view(&repo)?, &local)?.as_ref() != Some(tip) {
            return Err(changed());
        }
        let (keeper, kept_tip) = self.retaining_ref(name, tip, excluded)?;
        let action = match step {
            Step::RemoveWorktree => "verify",
            Step::DeleteBranch => "delete",
        };
        let input = format!("verify {keeper} {kept_tip}\n{action} {local} {tip}\n");
        let transaction = RefTransaction::prepare(self.git_workdir_cmd(), &input)?;
        let repo = self.reopen_repo()?;
        super::worktree::check_registrations(&repo)?;
        let refs = crate::refs::view(&repo)?;
        if direct_tip(&refs, &local)?.as_ref() != Some(tip)
            || direct_tip(&refs, &keeper)?.as_ref() != Some(&kept_tip)
        {
            return Err(changed());
        }
        Ok(transaction)
    }

    pub(in crate::repo) fn delete_cleanup_branch(
        &self,
        name: &str,
        tip: &CommitId,
        excluded: &[String],
    ) -> Result<Result<()>> {
        let transaction = self.prepare_cleanup(name, tip, excluded, Step::DeleteBranch)?;
        if self.branch_worktree_impl(name)?.is_some() {
            return Err(refused("a worktree is using the branch"));
        }
        transaction.commit()?;
        Ok(self
            .reopen_repo()
            .and_then(|repo| remove_cleanup_settings(&repo, name)))
    }

    pub(in crate::repo) fn remove_cleanup_worktree_impl(
        &self,
        target: &BranchCleanupTarget,
        excluded: &[String],
    ) -> Result<()> {
        let path = target
            .worktree
            .as_deref()
            .ok_or_else(|| refused("no worktree selected"))?;
        let _locks =
            self.prepare_cleanup(&target.name, &target.tip, excluded, Step::RemoveWorktree)?;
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
        let label = push_worktree_args(&mut cmd, &["remove"], path, None)?;
        run_git_with_output_uncancellable(cmd, &label)?;
        Ok(())
    }
}
