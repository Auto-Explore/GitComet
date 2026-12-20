use super::GixRepo;
use crate::util::{
    git_workdir_cmd_for, run_git_capture, run_git_with_output, validate_hex_commit_id,
    validate_ref_like_arg,
};
use gitcomet_core::branch_ops::{
    BRANCH_CHANGED, DIVERGED, FastForwardBranch, PushBranchTo, REMOTE_AHEAD, UPSTREAM_GONE,
};
use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CommandOutput, RefUpdate, RemoteRefUpdate, Result};

fn refused(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

impl GixRepo {
    /// The commit `reference` names, or `None` when it does not exist.
    fn resolve_commit(&self, reference: &str) -> Result<Option<CommitId>> {
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(format!("{reference}^{{commit}}"));
        Ok(run_git_capture(cmd, "git rev-parse branch tip")
            .ok()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .map(|id| CommitId(id.into())))
    }

    fn local_tip(&self, branch: &str) -> Result<CommitId> {
        self.resolve_commit(&format!("refs/heads/{branch}"))?
            .ok_or_else(|| refused(format!("The branch {branch} no longer exists.")))
    }

    fn check_fast_forward_target(&self, request: &FastForwardBranch) -> Result<()> {
        let branch = &request.branch;
        let holder = self.branch_holder_impl(branch)?;
        if holder
            .as_ref()
            .is_some_and(|path| self.is_own_workdir(path))
        {
            return Err(refused(
                "This branch is checked out here. Pull to update it instead.",
            ));
        }
        if holder != request.expected_worktree {
            return Err(refused(BRANCH_CHANGED));
        }
        if let Some(path) = holder {
            let repo = crate::open::open_worktree_repo(&path).map_err(|error| {
                crate::open::map_open_error(error, "open linked worktree", &path)
            })?;
            if crate::refs::operation_state(&repo)?.is_some()
                || repo.git_dir().join("sequencer").try_exists()?
            {
                return Err(refused(format!(
                    "Finish the Git operation in {} first.",
                    path.display()
                )));
            }
            if self
                .list_worktrees_impl()?
                .iter()
                .filter(|tree| tree.branch.as_ref() == Some(branch))
                .count()
                != 1
            {
                return Err(refused(
                    "The branch must be checked out in exactly one worktree.",
                ));
            }
            let mut status = git_workdir_cmd_for(&path);
            status.args([
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ]);
            if !run_git_capture(status, "git status in linked worktree")?.is_empty() {
                return Err(refused(format!(
                    "Commit or stash local changes in {} first.",
                    path.display()
                )));
            }
            let reference = format!("refs/heads/{branch}");
            if !crate::refs::head_name(&repo)?
                .is_some_and(|name| name.as_bstr() == reference.as_str())
                || super::remotes::configured_upstream_for(&repo, reference.as_bytes()).as_ref()
                    != Some(&request.upstream)
            {
                return Err(refused(BRANCH_CHANGED));
            }
        }
        if self.local_tip(branch)? != request.expected_tip {
            return Err(refused(BRANCH_CHANGED));
        }
        Ok(())
    }

    pub(super) fn fast_forward_branch_impl(
        &self,
        request: &FastForwardBranch,
    ) -> Result<CommandOutput> {
        let FastForwardBranch {
            branch,
            expected_tip,
            expected_worktree,
            upstream: Upstream { remote, .. },
            fetch,
        } = request;
        validate_ref_like_arg(branch, "branch name")?;
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(&request.upstream.branch, "upstream branch")?;
        validate_hex_commit_id(expected_tip)?;
        if *fetch {
            self.check_fast_forward_target(request)?;
        }
        let mut output = if *fetch {
            self.fetch_refspecs_with_output_impl(remote, &[request.refspec()])?
        } else {
            CommandOutput::empty_success("fast-forward without fetch")
        };
        let new_tip = self
            .resolve_commit(&request.tracking_ref())?
            .ok_or_else(|| refused(UPSTREAM_GONE))?;
        if new_tip == *expected_tip {
            self.check_fast_forward_target(request)?;
            output
                .stdout
                .push_str(&format!("{branch} is already up to date.\n"));
            return Ok(output);
        }
        if !self.commit_is_ancestor_impl(expected_tip, &new_tip)? {
            return Err(refused(DIVERGED));
        }
        self.check_fast_forward_target(request)?;
        if let Some(path) = expected_worktree {
            let mut cmd = git_workdir_cmd_for(path);
            cmd.args([
                "merge",
                "--ff-only",
                "--no-edit",
                "--no-autostash",
                "--no-overwrite-ignore",
                "--no-squash",
                "--",
                new_tip.as_ref(),
            ]);
            let merged = run_git_with_output(cmd, "git merge --ff-only in linked worktree")?;
            output.stdout.push_str(&merged.stdout);
            output.stderr.push_str(&merged.stderr);
        } else {
            self.update_refs_impl(&[RefUpdate {
                reference: format!("refs/heads/{branch}"),
                expected: Some(expected_tip.clone()),
                new: new_tip.clone(),
            }])
            .map_err(|error| {
                if self.local_tip(branch).ok().as_ref() != Some(expected_tip) {
                    refused(BRANCH_CHANGED)
                } else {
                    error
                }
            })?;
        }
        output.stdout.push_str(&format!(
            "Fast-forwarded {branch} to {}.\n",
            &new_tip.as_ref()[..new_tip.as_ref().len().min(10)]
        ));
        Ok(output)
    }

    pub(super) fn push_branch_to_impl(&self, request: &PushBranchTo) -> Result<CommandOutput> {
        let PushBranchTo {
            remote,
            remote_branch,
            expected_remote_tip,
            new_tip,
            local_branch,
            local_tip,
            set_upstream,
        } = request;
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(remote_branch, "remote branch")?;
        validate_ref_like_arg(local_branch, "branch name")?;
        validate_hex_commit_id(new_tip)?;
        validate_hex_commit_id(local_tip)?;
        if self.local_tip(local_branch)? != *local_tip {
            return Err(refused(BRANCH_CHANGED));
        }
        if new_tip != local_tip && !self.commit_is_ancestor_impl(new_tip, local_tip)? {
            return Err(refused(format!("That commit is not on {local_branch}.")));
        }
        if let Some(remote_tip) = expected_remote_tip {
            validate_hex_commit_id(remote_tip)?;
            if remote_tip == new_tip {
                return Err(refused("That commit is already published."));
            }
            // A lease alone would overwrite a remote branch the local one
            // no longer contains.
            if !self.commit_is_ancestor_impl(remote_tip, new_tip)? {
                return Err(refused(REMOTE_AHEAD));
            }
        }
        let mut output = self.push_refs_impl(
            remote,
            &[RemoteRefUpdate::Branch {
                branch: remote_branch.clone(),
                expected: expected_remote_tip.clone(),
                new: new_tip.clone(),
            }],
            false,
        )?;
        if *set_upstream {
            let upstream = Upstream {
                remote: remote.clone(),
                branch: remote_branch.clone(),
            };
            let set = self.set_upstream_branch_with_output_impl(local_branch, &upstream)?;
            output.stdout.push_str(&set.stdout);
            output.stderr.push_str(&set.stderr);
        }
        Ok(output)
    }
}
