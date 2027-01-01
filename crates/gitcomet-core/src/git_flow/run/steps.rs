//! Each step's done check and how it runs.

use crate::domain::CommitId;
use crate::git_flow::admission::branch_worktree_blockers;
use crate::git_flow::facts::read_branch_worktree;
use crate::git_flow::inputs::{BASE, GIT_TRUE, MANAGED};
use crate::git_flow::plan::{FlowBlocker, FlowStep, PushBranch, RemoteDelete, UpdateSource};
use crate::git_flow::record::{CreatedTag, FlowPause, PendingGit};
use crate::git_flow::run::{FlowRefusal, Run, blocked, refused};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::services::{
    BranchUpdate, CommandOutput, MergeFastForward, MergeOptions, RefUpdate, RemoteRefUpdate,
    Result, TagKind, WorktreeCheckout,
};
use crate::submodule_push::refuse_unpushed_submodule_pointers;
use std::path::{Path, PathBuf};

fn local_branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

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

    pub(super) fn expected_tip(&self, branch: &str) -> Option<&CommitId> {
        if let Some(position) = self
            .record
            .branches
            .iter()
            .find(|position| position.branch == branch)
        {
            return position.current.as_ref();
        }
        self.record
            .plan
            .reads
            .iter()
            .find(|tip| tip.branch == branch)
            .map(|tip| &tip.tip)
    }

    fn check_cleanup_tip(&self, branch: &str, actual: &CommitId) -> Result<()> {
        self.require_idle()?;
        if self.expected_tip(branch) != Some(actual) {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        for step in &self.record.plan.steps[..self.record.next_step] {
            let (into, result) = match step {
                FlowStep::Merge {
                    branch: source,
                    into,
                    ..
                } if source == branch => (into, actual),
                FlowStep::Squash {
                    branch: source,
                    into,
                    ..
                } if source == branch => {
                    let result = self
                        .expected_tip(into)
                        .ok_or_else(|| refused(FlowRefusal::SquashChanged))?;
                    (into, result)
                }
                _ => continue,
            };
            if self.contains(&self.required_tip(into)?, result)? {
                return Ok(());
            }
            return Err(refused(FlowRefusal::IntegrationMissing {
                branch: branch.to_owned(),
                into: into.clone(),
            }));
        }
        Err(refused(FlowRefusal::PlanChanged))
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
            FlowStep::CreateBranch { branch, at, .. } => self.created_at(branch, at, None),
            FlowStep::AddWorktree {
                branch, at, path, ..
            } => self.created_at(branch, at, Some(path)),
            FlowStep::RecordBase { .. } | FlowStep::Checkout { .. } => {
                if matches!(
                    self.record.plan.command,
                    crate::git_flow::plan::FlowCommand::Start { .. }
                ) {
                    let created = self
                        .record
                        .plan
                        .steps
                        .iter()
                        .find(|step| {
                            matches!(
                                step,
                                FlowStep::CreateBranch { .. } | FlowStep::AddWorktree { .. }
                            )
                        })
                        .ok_or_else(|| refused(FlowRefusal::PlanChanged))?;
                    if !self.is_done(created)? {
                        return Err(refused(FlowRefusal::PlanChanged));
                    }
                }
                Ok(false)
            }
            FlowStep::Push { .. } => Ok(false),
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
                if parents.as_slice() == std::slice::from_ref(base)
                    && let Some(expected) = &self.record.squash_tree
                    && self.repo.git_flow_squash_tree(Some(&into_tip))? == *expected
                {
                    return Ok(true);
                }
                Err(refused(FlowRefusal::SquashChanged))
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

    fn created_at(&self, branch: &str, at: &CommitId, worktree: Option<&Path>) -> Result<bool> {
        let Some(tip) = self.tip(branch)? else {
            return Ok(false);
        };
        if tip != *at {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        if worktree.is_none()
            && self
                .worktrees_of(branch)?
                .iter()
                .any(|path| *path != self.repo.spec().workdir)
        {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        if let Some(path) = worktree
            && !self
                .repo
                .list_worktrees(self.cancellation)?
                .iter()
                .any(|tree| {
                    tree.path == path
                        && !tree.missing
                        && tree.branch.as_deref() == Some(branch)
                        && tree.head.as_ref() == Some(at)
                })
        {
            return Err(refused(FlowRefusal::PlanChanged));
        }
        Ok(true)
    }

    pub(super) fn run_step(&mut self, step: &FlowStep) -> Result<()> {
        let output = match step {
            FlowStep::FastForward { branch, from, to } => {
                self.repo.apply_branch_updates_with_output(&[BranchUpdate {
                    update: RefUpdate {
                        reference: local_branch_ref(branch),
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
            } => self.repo.add_worktree_with_output(
                path,
                &WorktreeCheckout::NewBranch {
                    name: branch.clone(),
                    start: Some(at.as_ref().to_owned()),
                },
            )?,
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
                self.repo.git_flow_rebase(&local_branch_ref(onto))?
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
                self.repo
                    .git_flow_merge(&local_branch_ref(branch), &options)?
            }
            FlowStep::Squash {
                branch,
                into,
                message,
                hooks,
            } => {
                self.repo.checkout_branch(into)?;
                self.record.squash_base = Some(self.required_tip(into)?);
                self.record.pause = Some(FlowPause::Squash);
                self.save()?;
                let output = self
                    .repo
                    .squash_ref_with_output(&local_branch_ref(branch))?;
                self.commit_squash(message.as_ref(), *hooks)?;
                self.record.pause = None;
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
                    UpdateSource::Branch(branch) => local_branch_ref(branch),
                };
                let options = MergeOptions {
                    fast_forward: MergeFastForward::Never,
                    message: Some(message.clone()),
                    hooks: *hooks,
                };
                self.repo.git_flow_merge(&reference, &options)?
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
        if matches!(step, FlowStep::Merge { .. } | FlowStep::Update { .. })
            && (self.repo.git_flow_pending(self.cancellation)? != PendingGit::Idle
                || !self.is_done(step)?)
        {
            return Err(refused(FlowRefusal::MergeIncomplete));
        }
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
        let mut tips = Vec::with_capacity(branches.len());
        for pushed in branches {
            let new = self.expected_tip(&pushed.branch);
            let actual = self.tip(&pushed.branch)?;
            let Some(new) = new.filter(|id| Some(*id) == actual.as_ref()) else {
                let reference = local_branch_ref(&pushed.branch);
                return Err(refused(FlowRefusal::PublicationChanged(reference)));
            };
            if !pushed.allow_non_fast_forward
                && let Some(remote_tip) = &pushed.expected
                && !self.contains(new, remote_tip)?
            {
                return Err(refused(FlowRefusal::UnconfirmedForcePush(format!(
                    "{remote}/{}",
                    pushed.branch
                ))));
            }
            tips.push(new.clone());
            updates.push(RemoteRefUpdate::Branch {
                branch: pushed.branch.clone(),
                expected: pushed.expected.clone(),
                new: new.clone(),
            });
        }
        refuse_unpushed_submodule_pointers(self.repo, self.submodule_guard, &tips)?;
        if let Some(tag) = tag {
            let actual = self.repo.git_flow_tag_object(tag)?;
            let Some(new) = self
                .record
                .tag_object
                .as_ref()
                .filter(|id| Some(*id) == actual.as_ref())
            else {
                return Err(refused(FlowRefusal::PublicationChanged(format!(
                    "refs/tags/{tag}"
                ))));
            };
            updates.push(RemoteRefUpdate::Tag {
                tag: tag.to_owned(),
                new: new.clone(),
            });
        }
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

    fn delete_branch(&mut self, branch: &str) -> Result<()> {
        let inputs = self.repo.git_flow_inputs(self.cancellation)?;
        let value = |key| {
            inputs
                .local_value(&key)
                .map(|value| value.unwrap_or(GIT_TRUE).to_owned())
        };
        self.record.deleted_base = value(FlowKey::branch(branch, BASE));
        self.record.deleted_managed = value(FlowKey::worktree(branch, MANAGED));
        self.save()?;
        self.repo.delete_branch_force(branch)?;
        self.outputs.push(CommandOutput::empty_success(format!(
            "git branch -D {branch}"
        )));
        Ok(())
    }
}
