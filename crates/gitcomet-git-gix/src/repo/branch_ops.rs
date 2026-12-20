//! Fast-forwarding and pushing a branch without checking it out. Every
//! check lives here, so each caller gets them: the tips the user saw, the
//! ancestry that makes the move safe, and no working folder on the branch.

use super::GixRepo;
use crate::util::{run_git_capture, validate_hex_commit_id, validate_ref_like_arg};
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

    /// Refuses a branch a working folder has checked out, or is rebasing or
    /// bisecting from: moving it would leave that folder behind the branch.
    fn require_unchecked_out(&self, branch: &str) -> Result<()> {
        match self.branch_holder_impl(branch)? {
            Some(path) if self.is_own_workdir(&path) => Err(refused(
                "This branch is checked out here. Pull to update it instead.",
            )),
            Some(path) => Err(refused(format!("Checked out in {}.", path.display()))),
            None => Ok(()),
        }
    }

    pub(super) fn fast_forward_branch_impl(
        &self,
        request: &FastForwardBranch,
    ) -> Result<CommandOutput> {
        let FastForwardBranch {
            branch,
            expected_tip,
            upstream: Upstream { remote, .. },
            fetch,
        } = request;
        validate_ref_like_arg(branch, "branch name")?;
        validate_ref_like_arg(&request.upstream.branch, "upstream branch")?;
        validate_hex_commit_id(expected_tip)?;
        self.require_unchecked_out(branch)?;
        if self.local_tip(branch)? != *expected_tip {
            return Err(refused(BRANCH_CHANGED));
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
            output
                .stdout
                .push_str(&format!("{branch} is already up to date.\n"));
            return Ok(output);
        }
        if !self.commit_is_ancestor_impl(expected_tip, &new_tip)? {
            return Err(refused(DIVERGED));
        }
        // A checkout may have started while the fetch ran.
        self.require_unchecked_out(branch)?;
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
