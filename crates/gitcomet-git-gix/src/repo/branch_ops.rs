use super::pull::{unique_tracking_ref, upstream_matches};
use super::remotes::{UpstreamBranch, push_destinations, write_branch_upstream_config};
use super::{GixRepo, object_id_from_commit_id, oid_to_arc_str};
use crate::util::{
    git_workdir_cmd_for, push_read_only_diff_flags, run_git_capture, run_git_with_output,
    validate_ref_like_arg,
};
use gitcomet_core::branch_ops::{
    BRANCH_CHANGED, DIVERGED, FastForwardBranch, PushBranchTo, REMOTE_AHEAD, UPSTREAM_GONE,
};
use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{
    CommandOutput, PreparedFastForward, RefUpdate, RemoteRefUpdate, Result,
};
use std::path::Path;

fn refused(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

fn validate_branch(name: &str) -> Result<()> {
    validate_ref_like_arg(name, "branch name")?;
    gix::refs::FullName::try_from(format!("refs/heads/{name}"))
        .map_err(|error| refused(format!("Invalid branch name: {error}")))?;
    Ok(())
}

fn direct_tip(refs: &crate::refs::RefsView<'_>, name: &str) -> Result<Option<CommitId>> {
    match refs.find_exact(name)?.map(|record| record.target) {
        Some(gix::refs::Target::Object(id)) => Ok(Some(CommitId(oid_to_arc_str(&id)))),
        Some(gix::refs::Target::Symbolic(_)) => Err(refused(format!(
            "{name} is a symbolic reference. Select a branch instead."
        ))),
        None => Ok(None),
    }
}

fn check_local_branch(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    branch: &str,
    tip: &CommitId,
    upstream: Option<&Upstream>,
) -> Result<()> {
    let local_ref = format!("refs/heads/{branch}");
    if direct_tip(refs, &local_ref)?.as_ref() != Some(tip)
        || !upstream_matches(repo, branch, upstream)?
    {
        return Err(refused(BRANCH_CHANGED));
    }
    Ok(())
}

fn tracking_branch(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    upstream: &Upstream,
) -> Result<(String, Option<CommitId>)> {
    validate_ref_like_arg(&upstream.remote, "remote name")?;
    validate_branch(&upstream.branch)?;
    let tracking = unique_tracking_ref(repo, upstream)?;
    if !tracking.starts_with("refs/remotes/") {
        return Err(refused(
            "The upstream must map to a remote-tracking branch.",
        ));
    }
    let tip = direct_tip(refs, &tracking)?;
    Ok((tracking, tip))
}

fn check_linked_checkout(
    repo: &gix::Repository,
    path: &Path,
    request: &FastForwardBranch,
) -> Result<()> {
    if crate::refs::operation_state(repo)?.is_some()
        || repo.git_dir().join("sequencer").try_exists()?
    {
        return Err(refused(format!(
            "Finish the Git operation in {} first.",
            path.display()
        )));
    }
    let reference = format!("refs/heads/{}", request.branch);
    if !crate::refs::head_name(repo)?.is_some_and(|name| name.as_bstr() == reference.as_str())
        || !upstream_matches(repo, &request.branch, Some(&request.upstream))?
    {
        return Err(refused(BRANCH_CHANGED));
    }
    let mut status = git_workdir_cmd_for(path);
    push_read_only_diff_flags(&mut status);
    status.args([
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
    Ok(())
}

impl GixRepo {
    /// The lease checks the current tip. Use the actual parents for the
    /// ancestry check because local replacements and grafts stay behind.
    fn is_ancestor_without_replacements(
        &self,
        ancestor: &CommitId,
        descendant: &CommitId,
    ) -> Result<bool> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("--no-replace-objects").env("GIT_GRAFT_FILE", "");
        Self::check_commit_ancestry(cmd, ancestor, descendant)
    }

    fn check_fast_forward_target(
        &self,
        repo: &gix::Repository,
        refs: &crate::refs::RefsView<'_>,
        request: &FastForwardBranch,
    ) -> Result<()> {
        let holder = self.unique_branch_holder(repo, &request.branch)?;
        if let Some((path, _)) = &holder
            && self.is_own_workdir(path)
        {
            return Err(refused(
                "This branch is checked out here. Pull to update it instead.",
            ));
        }
        if holder.as_ref().map(|(path, _)| path) != request.expected_worktree.as_ref() {
            return Err(refused(BRANCH_CHANGED));
        }
        if let Some((path, linked)) = holder {
            check_linked_checkout(&linked, &path, request)?;
        }
        check_local_branch(
            repo,
            refs,
            &request.branch,
            &request.expected_tip,
            Some(&request.upstream),
        )
    }

    fn fetch_branch_upstream(
        &self,
        request: &FastForwardBranch,
        tracking: &str,
    ) -> Result<CommandOutput> {
        let refspec = request.refspec(tracking);
        let remote = &request.upstream.remote;
        let mut cmd = self.git_workdir_cmd();
        cmd.args([
            "fetch",
            "--progress",
            "--no-prune",
            "--no-prune-tags",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            remote,
            &refspec,
        ]);
        let label = format!("git fetch --refmap= {remote} {refspec}");
        run_git_with_output(cmd, &label)
    }

    pub(super) fn prepare_branch_fast_forward_impl<'a>(
        &'a self,
        request: &'a FastForwardBranch,
    ) -> Result<PreparedFastForward<'a>> {
        validate_branch(&request.branch)?;
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo)?;
        if request.fetch {
            self.check_fast_forward_target(&repo, &refs, request)?;
        }
        let (tracking, tip) = tracking_branch(&repo, &refs, &request.upstream)?;
        let (tip, mut output) = if request.fetch {
            let output = self.fetch_branch_upstream(request, &tracking)?;
            (direct_tip(&crate::refs::view(&repo)?, &tracking)?, output)
        } else {
            (
                tip,
                CommandOutput::empty_success("fast-forward without fetch"),
            )
        };
        let new_tip = tip.ok_or_else(|| refused(UPSTREAM_GONE))?;
        let expected = &request.expected_tip;
        let advances =
            expected != &new_tip && self.is_ancestor_without_replacements(expected, &new_tip)?;
        if !advances
            && expected != &new_tip
            && !self.is_ancestor_without_replacements(&new_tip, expected)?
        {
            return Err(refused(DIVERGED));
        }

        // Reopen after waiting for the gate. Another fetch, checkout, or save
        // may have completed while we were fetching or walking the history.
        Ok(Box::new(move || {
            let _operation = self.operation_lease()?;
            let repo = self.reopen_repo()?;
            let refs = crate::refs::view(&repo)?;
            let (current_ref, current_tip) = tracking_branch(&repo, &refs, &request.upstream)?;
            if current_ref != tracking || current_tip.as_ref() != Some(&new_tip) {
                return Err(refused(BRANCH_CHANGED));
            }
            self.check_fast_forward_target(&repo, &refs, request)?;
            if advances {
                self.apply_branch_fast_forward(&repo, request, &new_tip, &mut output)?;
            } else {
                output
                    .stdout
                    .push_str(&format!("{} is already up to date.\n", request.branch));
            }
            Ok(output)
        }))
    }

    fn apply_branch_fast_forward(
        &self,
        repo: &gix::Repository,
        request: &FastForwardBranch,
        new_tip: &CommitId,
        output: &mut CommandOutput,
    ) -> Result<()> {
        let branch = &request.branch;
        let expected = &request.expected_tip;
        if let Some(path) = &request.expected_worktree {
            let mut cmd = git_workdir_cmd_for(path);
            cmd.args([
                "-c",
                "submodule.recurse=false",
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
            let reference = format!("refs/heads/{branch}");
            let update = RefUpdate {
                reference,
                expected: Some(expected.clone()),
                new: new_tip.clone(),
            };
            if let Err(error) = self.update_refs_impl(std::slice::from_ref(&update)) {
                let current = direct_tip(&crate::refs::view(repo)?, &update.reference)?;
                return Err(if current.as_ref() != Some(expected) {
                    refused(BRANCH_CHANGED)
                } else {
                    error
                });
            }
        }
        output.stdout.push_str(&format!(
            "Fast-forwarded {branch} to {:.10}.\n",
            new_tip.as_ref()
        ));
        Ok(())
    }

    fn check_push_target(&self, request: &PushBranchTo, destination: &Upstream) -> Result<()> {
        validate_branch(&request.local_branch)?;
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo)?;
        check_local_branch(
            &repo,
            &refs,
            &request.local_branch,
            &request.local_tip,
            (!request.set_upstream).then_some(destination),
        )?;
        let (_, tracking_tip) = tracking_branch(&repo, &refs, destination)?;
        if request.expected_remote_tip != tracking_tip {
            return Err(refused("The remote-tracking branch changed. Try again."));
        }
        if let Some(expected) = request.expected_destinations {
            let remote = repo.find_remote(request.remote.as_str()).ok();
            if remote.as_ref().map(push_destinations) != Some(expected) {
                return Err(refused(
                    "The push destinations changed. Check the remote and try again.",
                ));
            }
        }
        if object_id_from_commit_id(&request.new_tip, repo.object_hash()).is_none() {
            return Err(refused("Select a commit by its full ID."));
        }
        // Git can exit successfully without publishing the branch in this mode.
        if repo
            .config_snapshot()
            .string("push.recurseSubmodules")
            .is_some_and(|mode| mode.eq_ignore_ascii_case(b"only"))
        {
            return Err(refused(
                "Git is set to push submodules only. Change push.recurseSubmodules to push this branch.",
            ));
        }
        Ok(())
    }

    pub(super) fn push_branch_to_impl(&self, request: &PushBranchTo) -> Result<CommandOutput> {
        let destination = Upstream {
            remote: request.remote.clone(),
            branch: request.remote_branch.clone(),
        };
        self.check_push_target(request, &destination)?;
        let new_tip = &request.new_tip;
        if request.partial()
            && !self.is_ancestor_without_replacements(new_tip, &request.local_tip)?
        {
            return Err(refused(format!(
                "That commit is not on {}.",
                request.local_branch
            )));
        }
        if let Some(remote_tip) = &request.expected_remote_tip {
            if remote_tip == new_tip {
                return Err(refused("That commit is already published."));
            }
            if !self.is_ancestor_without_replacements(remote_tip, new_tip)? {
                return Err(refused(REMOTE_AHEAD));
            }
        }
        let mut output = self.push_refs_impl(
            &request.remote,
            &[RemoteRefUpdate::Branch {
                branch: request.remote_branch.clone(),
                expected: request.expected_remote_tip.clone(),
                new: new_tip.clone(),
            }],
            false,
        )?;
        if request.set_upstream {
            let result = self.reopen_repo().and_then(|repo| {
                check_local_branch(
                    &repo,
                    &crate::refs::view(&repo)?,
                    &request.local_branch,
                    &request.local_tip,
                    None,
                )?;
                write_branch_upstream_config(
                    &repo,
                    &request.local_branch,
                    &destination,
                    UpstreamBranch::FirstPush,
                )
            });
            if let Err(error) = result {
                super::remotes_push::report_unsaved_upstream(
                    &mut output,
                    &request.local_branch,
                    &destination,
                    error,
                );
            }
        } else {
            self.clear_pending_upstream_if_matches(&request.local_branch, &destination);
        }
        Ok(output)
    }
}
