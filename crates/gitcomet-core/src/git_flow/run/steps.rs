//! Each step's done check and how it runs.

use crate::domain::CommitId;
use crate::git_flow::admission::branch_worktree_blockers;
use crate::git_flow::facts::read_branch_worktree;
use crate::git_flow::inputs::{BASE, GIT_TRUE, MANAGED};
use crate::git_flow::plan::{FlowBlocker, FlowStep, PushBranch, RemoteDelete, UpdateSource};
use crate::git_flow::record::CreatedTag;
use crate::git_flow::run::{FlowRefusal, Run, blocked, refused, squash_message};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{
    BranchUpdate, CommandOutput, MergeFastForward, MergeOptions, RefUpdate, RemoteRefUpdate,
    Result, TagKind, WorktreeCheckout,
};
use std::path::{Path, PathBuf};

impl Run<'_> {
    /// The local branch's tip; `None` when it does not exist.
    pub(super) fn tip(&self, branch: &str) -> Result<Option<CommitId>> {
        Ok(self
            .repo
            .list_branches(self.cancellation)?
            .into_iter()
            .find(|local| local.name == branch)
            .map(|local| local.target))
    }

    fn required_tip(&self, branch: &str) -> Result<CommitId> {
        self.tip(branch)?.ok_or_else(|| {
            blocked(FlowBlocker::MissingBranch {
                branch: branch.to_owned(),
            })
        })
    }

    /// The commit the tag names; `None` when there is no such tag.
    pub(super) fn tag_commit(&self, tag: &str) -> Result<Option<CommitId>> {
        Ok(self
            .repo
            .list_tags(self.cancellation)?
            .into_iter()
            .find(|found| found.name == tag)
            .map(|found| found.target))
    }

    pub(super) fn worktrees_of(&self, branch: &str) -> Result<Vec<PathBuf>> {
        Ok(self
            .repo
            .list_worktrees(self.cancellation)?
            .into_iter()
            .filter(|worktree| worktree.branch.as_deref() == Some(branch))
            .map(|worktree| worktree.path)
            .collect())
    }

    fn check_cleanup_tip(&self, branch: &str, actual: &CommitId) -> Result<()> {
        let expected = self
            .record
            .branches
            .iter()
            .find(|position| position.branch == branch)
            .and_then(|position| position.current.as_ref())
            .or_else(|| {
                self.record
                    .plan
                    .reads
                    .iter()
                    .find(|tip| tip.branch == branch)
                    .map(|tip| &tip.tip)
            });
        if expected != Some(actual) {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        Ok(())
    }

    fn worktree_cleanup_done(&self, branch: &str, path: &Path, remove: bool) -> Result<bool> {
        let trees = self.repo.list_worktrees(self.cancellation)?;
        let Some(tree) = trees.iter().find(|tree| tree.path == path) else {
            return Ok(true);
        };
        if !remove && tree.branch.as_deref() != Some(branch) {
            return Ok(true);
        }
        if (remove && trees.first().is_some_and(|main| main.path == path))
            || tree.path == self.repo.spec().workdir
            || tree.branch.as_deref() != Some(branch)
            || tree.missing
        {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        self.check_cleanup_tip(
            branch,
            tree.head
                .as_ref()
                .ok_or_else(|| refused(FlowRefusal::PlanChanged))?,
        )?;
        let current =
            read_branch_worktree(self.repo, branch, path.to_owned(), true, self.cancellation)?;
        let blockers = branch_worktree_blockers(branch, path, &current.state);
        if !blockers.is_empty() {
            return Err(refused(FlowRefusal::Blocked(blockers)));
        }
        if remove && current.untracked {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        Ok(false)
    }

    fn contains(&self, branch_tip: &CommitId, commit: &CommitId) -> Result<bool> {
        self.repo.commit_is_ancestor(commit, branch_tip)
    }

    fn source_commit(&self, source: &UpdateSource) -> Result<CommitId> {
        match source {
            UpdateSource::Branch(branch) => self.required_tip(branch),
            UpdateSource::Tag(tag) => self
                .tag_commit(tag)?
                .ok_or_else(|| blocked(FlowBlocker::MissingTag { tag: tag.clone() })),
        }
    }

    /// Whether the step's effect is already in the repository, so a run cut
    /// off anywhere, or finished by hand, skips it.
    pub(super) fn is_done(&self, step: &FlowStep) -> Result<bool> {
        match step {
            FlowStep::FastForward { branch, to, .. } => Ok(self.tip(branch)?.as_ref() == Some(to)),
            FlowStep::CreateBranch { branch, .. } => Ok(self.tip(branch)?.is_some()),
            FlowStep::AddWorktree { branch, .. } => Ok(!self.worktrees_of(branch)?.is_empty()),
            FlowStep::RecordBase { .. } | FlowStep::Checkout { .. } | FlowStep::Push { .. } => {
                Ok(false)
            }
            FlowStep::Rebase { branch, onto, .. } => {
                self.contains(&self.required_tip(branch)?, &self.required_tip(onto)?)
            }
            FlowStep::Merge { branch, into, .. } => {
                self.contains(&self.required_tip(into)?, &self.required_tip(branch)?)
            }
            FlowStep::Update { branch, source, .. } => {
                self.contains(&self.required_tip(branch)?, &self.source_commit(source)?)
            }
            FlowStep::Squash { branch, into, .. } => {
                let into_tip = self.required_tip(into)?;
                if self.contains(&into_tip, &self.required_tip(branch)?)? {
                    return Ok(true);
                }
                let Some(base) = &self.record.squash_base else {
                    return Ok(false);
                };
                if into_tip == *base {
                    return Ok(false);
                }
                let parents = self.repo.resolve_commit(&into_tip)?.parent_ids;
                Ok(parents.first() == Some(base))
            }
            FlowStep::Tag { tag, on, .. } => match self.tag_commit(tag)? {
                None => Ok(false),
                Some(commit) if commit == self.required_tip(on)? => Ok(true),
                Some(_) => Err(blocked(FlowBlocker::TagExists { tag: tag.clone() })),
            },
            FlowStep::RemoveWorktree { branch, path } => {
                self.worktree_cleanup_done(branch, path, true)
            }
            FlowStep::DetachWorktree { branch, path } => {
                self.worktree_cleanup_done(branch, path, false)
            }
            FlowStep::DeleteBranch { branch } => {
                let Some(tip) = self.tip(branch)? else {
                    return Ok(true);
                };
                self.check_cleanup_tip(branch, &tip)?;
                Ok(false)
            }
        }
    }

    pub(super) fn run_step(&mut self, step: &FlowStep) -> Result<()> {
        let output = match step {
            FlowStep::FastForward { branch, from, to } => {
                self.repo.apply_branch_updates_with_output(&[BranchUpdate {
                    update: RefUpdate {
                        reference: format!("refs/heads/{branch}"),
                        expected: Some(from.clone()),
                        new: to.clone(),
                    },
                    worktrees: self.worktrees_of(branch)?,
                }])?
            }
            FlowStep::CreateBranch { branch, at, .. } => {
                self.repo.create_branch(branch, at)?;
                return Ok(());
            }
            FlowStep::AddWorktree {
                branch, at, path, ..
            } => {
                let output = self.repo.add_worktree_with_output(
                    path,
                    &WorktreeCheckout::NewBranch {
                        name: branch.clone(),
                        start: Some(at.as_ref().to_owned()),
                    },
                )?;
                self.repo.apply_git_flow_config(&[ConfigEdit::Set {
                    key: FlowKey::worktree(branch, MANAGED),
                    value: GIT_TRUE.to_owned(),
                }])?;
                output
            }
            FlowStep::RecordBase { branch, base } => {
                self.repo.apply_git_flow_config(&[ConfigEdit::Set {
                    key: FlowKey::branch(branch, BASE),
                    value: base.clone(),
                }])?;
                return Ok(());
            }
            FlowStep::Checkout { branch } => {
                self.repo.checkout_branch(branch)?;
                return Ok(());
            }
            FlowStep::Rebase { branch, onto, .. } => {
                self.repo.checkout_branch(branch)?;
                self.repo.rebase_with_output(onto)?
            }
            FlowStep::Merge {
                branch,
                into,
                fast_forward,
                message,
                hooks,
            } => {
                self.repo.checkout_branch(into)?;
                let options = MergeOptions {
                    fast_forward: *fast_forward,
                    message: Some(message.clone()),
                    hooks: *hooks,
                };
                self.repo.merge_ref_with_output(branch, &options)?
            }
            FlowStep::Squash {
                branch,
                into,
                message,
                hooks,
            } => {
                self.repo.checkout_branch(into)?;
                self.record.squash_base = Some(self.required_tip(into)?);
                self.save()?;
                let output = self.repo.squash_ref_with_output(branch)?;
                let message = squash_message(self.repo, message.as_ref())?;
                self.repo.commit_with_hooks(&message, None, *hooks)?;
                output
            }
            FlowStep::Tag {
                tag,
                on,
                message,
                signing,
            } => {
                let target = self.required_tip(on)?;
                let kind = TagKind::Annotated {
                    message: message.clone(),
                    signing: signing.clone(),
                };
                let output = self
                    .repo
                    .create_tag_with_output(tag, target.as_ref(), &kind)?;
                self.record.created_tag = Some(CreatedTag {
                    name: tag.clone(),
                    target,
                });
                output
            }
            FlowStep::Update {
                branch,
                source,
                message,
                hooks,
            } => {
                self.repo.checkout_branch(branch)?;
                let reference = match source {
                    UpdateSource::Tag(tag) => format!("refs/tags/{tag}"),
                    UpdateSource::Branch(branch) => branch.clone(),
                };
                let options = MergeOptions {
                    fast_forward: MergeFastForward::Never,
                    message: Some(message.clone()),
                    hooks: *hooks,
                };
                self.repo.merge_ref_with_output(&reference, &options)?
            }
            FlowStep::RemoveWorktree { path, .. } => {
                self.record.removed_worktree = Some(path.clone());
                self.save()?;
                self.repo.remove_worktree_with_output(path)?
            }
            FlowStep::DetachWorktree { path, .. } => self.repo.detach_worktree_head(path)?,
            FlowStep::DeleteBranch { branch } => {
                self.delete_branch(branch)?;
                return Ok(());
            }
            FlowStep::Push {
                remote,
                branches,
                tag,
                delete,
            } => self.push(remote, branches, tag.as_deref(), delete.as_ref())?,
        };
        self.outputs.push(output);
        Ok(())
    }

    /// Step 10's one atomic push, each ref under the lease the plan read.
    fn push(
        &mut self,
        remote: &str,
        branches: &[PushBranch],
        tag: Option<&str>,
        delete: Option<&RemoteDelete>,
    ) -> Result<CommandOutput> {
        let mut updates = Vec::with_capacity(branches.len() + 2);
        for pushed in branches {
            updates.push(RemoteRefUpdate::Branch {
                branch: pushed.branch.clone(),
                expected: pushed.expected.clone(),
                new: self.required_tip(&pushed.branch)?,
            });
        }
        updates.extend(tag.map(|tag| RemoteRefUpdate::Tag {
            tag: tag.to_owned(),
        }));
        updates.extend(delete.map(|delete| RemoteRefUpdate::DeleteBranch {
            branch: delete.branch.clone(),
            expected: delete.expected.clone(),
        }));
        let output = self
            .repo
            .push_refs_with_lease_with_output(remote, &updates, true)?;
        self.record.pushed = true;
        Ok(output)
    }

    /// Clears the branch's `base` and `managed` keys, keeping the base in the
    /// record first, then deletes the branch: its done check is that the
    /// branch is gone, so the keys go before it.
    fn delete_branch(&mut self, branch: &str) -> Result<()> {
        if self.record.deleted_base.is_none() {
            self.record.deleted_base = self
                .repo
                .git_flow_inputs(self.cancellation)?
                .branch_base(branch);
            self.save()?;
        }
        self.repo.apply_git_flow_config(&[
            ConfigEdit::Unset {
                key: FlowKey::branch(branch, BASE),
            },
            ConfigEdit::Unset {
                key: FlowKey::worktree(branch, MANAGED),
            },
        ])?;
        self.repo.delete_branch_force(branch)?;
        self.outputs.push(CommandOutput::empty_success(format!(
            "git branch -D {branch}"
        )));
        Ok(())
    }
}
