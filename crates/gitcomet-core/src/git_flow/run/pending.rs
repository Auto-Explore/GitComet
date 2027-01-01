use super::{FlowRefusal, Run, refused, squash_message};
use crate::domain::{CommitId, FileStatusKind};
use crate::git_flow::plan::{FlowStep, UpdateSource};
use crate::git_flow::record::{FlowPause, PendingGit};
use crate::services::{GitHooks, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

impl Run<'_> {
    fn on_destination(&self, branch: &str) -> Result<bool> {
        Ok(self.repo.current_branch(self.cancellation)? == branch
            && self.expected_tip(branch).is_some()
            && self.tip(branch)?.as_ref() == self.expected_tip(branch))
    }

    fn merging(&self, source: &UpdateSource, head: &CommitId) -> Result<bool> {
        match source {
            UpdateSource::Branch(branch) => {
                Ok(self.expected_tip(branch) == Some(head)
                    && self.tip(branch)?.as_ref() == Some(head))
            }
            UpdateSource::Tag(tag) => {
                let Some(object) = &self.record.tag_object else {
                    return Ok(false);
                };
                Ok(self.repo.git_flow_tag_object(tag)?.as_ref() == Some(object)
                    && (head == object || self.tag_commit(tag)?.as_ref() == Some(head)))
            }
        }
    }

    pub(super) fn squash_source_matches(&self, branch: &str) -> Result<bool> {
        let Some(source) = self.expected_tip(branch) else {
            return Ok(false);
        };
        let message = self.repo.prepared_squash_message()?;
        Ok(message
            .lines()
            .any(|line| line.strip_prefix("commit ") == Some(source.as_ref())))
    }

    fn squash_message_hash(&self) -> Result<[u8; 32]> {
        Ok(Sha256::digest(self.repo.prepared_squash_message()?.as_bytes()).into())
    }

    fn matches_pending(&self, step: &FlowStep, pending: &PendingGit) -> Result<bool> {
        Ok(match (step, pending) {
            (FlowStep::Merge { branch, into, .. }, PendingGit::Merge(head)) => {
                self.on_destination(into)?
                    && self.expected_tip(branch) == Some(head)
                    && self.tip(branch)?.as_ref() == Some(head)
            }
            (FlowStep::Update { branch, source, .. }, PendingGit::Merge(head)) => {
                self.on_destination(branch)? && self.merging(source, head)?
            }
            (
                FlowStep::Rebase { branch, onto, .. },
                PendingGit::Rebase {
                    branch: active,
                    original,
                    onto: base,
                },
            ) => {
                branch == active
                    && self.expected_tip(branch) == Some(original)
                    && self.expected_tip(onto) == Some(base)
                    && self.tip(branch)?.as_ref() == Some(original)
                    && self.tip(onto)?.as_ref() == Some(base)
            }
            (FlowStep::Squash { branch, into, .. }, PendingGit::Squash) => {
                self.on_destination(into)?
                    && self.record.squash_base.as_ref() == self.expected_tip(into)
                    && self.tip(branch)?.as_ref() == self.expected_tip(branch)
            }
            _ => false,
        })
    }

    fn pending_paths(&self) -> Result<Vec<PathBuf>> {
        let status = self.repo.status(self.cancellation)?;
        Ok(status
            .staged
            .iter()
            .chain(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.kind == FileStatusKind::Conflicted),
            )
            .map(|file| file.path.clone())
            .collect())
    }

    pub(super) fn pause_for(&mut self, step: &FlowStep) -> Result<Option<FlowPause>> {
        if matches!(step, FlowStep::Push { .. }) {
            return Ok(Some(FlowPause::Push));
        }
        let pending = self.repo.git_flow_pending(self.cancellation)?;
        if !self.matches_pending(step, &pending)? {
            return Ok(None);
        }
        Ok(match pending {
            PendingGit::Merge(_) => Some(FlowPause::Merge),
            PendingGit::Rebase { .. } => Some(FlowPause::Rebase),
            PendingGit::Squash => {
                self.record.squash_message_hash = Some(self.squash_message_hash()?);
                self.record.squash_paths = Some(self.pending_paths()?);
                Some(FlowPause::Squash)
            }
            _ => None,
        })
    }

    fn owned_operation(&self) -> Result<Option<FlowPause>> {
        let pending = self.repo.git_flow_pending(self.cancellation)?;
        if pending == PendingGit::Idle {
            return Ok(None);
        }
        let step = self.record.plan.steps.get(self.record.next_step);
        let pause = match pending {
            PendingGit::Merge(_) => FlowPause::Merge,
            PendingGit::Rebase { .. } => FlowPause::Rebase,
            PendingGit::Squash => FlowPause::Squash,
            _ => return Err(refused(FlowRefusal::OperationChanged)),
        };
        if self.record.pause != Some(pause)
            || self.record.restoring.is_some()
            || !self.matches_pending(
                step.ok_or_else(|| refused(FlowRefusal::OperationChanged))?,
                &pending,
            )?
        {
            return Err(refused(FlowRefusal::OperationChanged));
        }
        if let (FlowPause::Squash, Some(FlowStep::Squash { branch, .. })) = (pause, step) {
            let same_message = match self.record.squash_message_hash {
                Some(hash) => hash == self.squash_message_hash()?,
                None => self.squash_source_matches(branch)?,
            };
            let paths = self.pending_paths()?;
            if !same_message
                || paths.is_empty()
                || self
                    .record
                    .squash_paths
                    .as_ref()
                    .is_some_and(|original| paths.iter().any(|path| !original.contains(path)))
            {
                return Err(refused(FlowRefusal::OperationChanged));
            }
        }
        Ok(Some(pause))
    }

    pub(super) fn commit_squash(
        &mut self,
        message: Option<&String>,
        hooks: GitHooks,
    ) -> Result<()> {
        let message = squash_message(self.repo, message)?;
        self.record.squash_tree = Some(self.repo.git_flow_squash_tree(None)?);
        self.save()?;
        self.repo.commit_with_hooks(&message, None, hooks)?;
        self.note(format!(
            "Commit the squash: {}",
            message.lines().next().unwrap_or_default()
        ));
        Ok(())
    }

    pub(super) fn resolve_pause(&mut self) -> Result<()> {
        let active = self.owned_operation()?;
        let step = self.record.plan.steps.get(self.record.next_step).cloned();
        match (active, &step) {
            (
                Some(FlowPause::Merge),
                Some(FlowStep::Merge { hooks, .. } | FlowStep::Update { hooks, .. }),
            ) => {
                let message = self
                    .repo
                    .merge_commit_message(self.cancellation)?
                    .ok_or_else(|| refused(FlowRefusal::MergeIncomplete))?;
                self.repo.commit_with_hooks(&message, None, *hooks)?;
                self.note(format!("Commit the merge: {message}"));
            }
            (Some(FlowPause::Rebase), _) => {
                self.outputs.push(self.repo.rebase_continue_with_output()?);
            }
            (Some(FlowPause::Squash), Some(FlowStep::Squash { message, hooks, .. })) => {
                self.commit_squash(message.as_ref(), *hooks)?;
            }
            (None, Some(step @ FlowStep::Squash { .. }))
                if self.record.pause == Some(FlowPause::Squash) && !self.is_done(step)? =>
            {
                return Err(refused(FlowRefusal::SquashChanged));
            }
            _ => {}
        }
        self.record.pause = None;
        self.save()
    }

    pub(super) fn abort_git_operation(&mut self) -> Result<()> {
        let output = match self.owned_operation()? {
            Some(FlowPause::Rebase) => self.repo.rebase_abort_with_output()?,
            Some(FlowPause::Merge) => self.repo.merge_abort_with_output()?,
            Some(FlowPause::Squash) => self.repo.git_flow_abort_squash()?,
            _ if self.record.pause == Some(FlowPause::Squash) => {
                let Some(FlowStep::Squash { into, .. }) =
                    self.record.plan.steps.get(self.record.next_step)
                else {
                    return Err(refused(FlowRefusal::OperationChanged));
                };
                let status = self.repo.status(self.cancellation)?;
                if self.repo.current_branch(self.cancellation)? != *into
                    || !status.staged.is_empty()
                    || status
                        .unstaged
                        .iter()
                        .any(|file| file.kind != FileStatusKind::Untracked)
                {
                    return Err(refused(FlowRefusal::OperationChanged));
                }
                self.note(format!(
                    "No pending squash. Leave {into} at its current commit."
                ));
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.outputs.push(output);
        Ok(())
    }

    pub(super) fn require_idle(&self) -> Result<()> {
        if self.repo.git_flow_pending(self.cancellation)? != PendingGit::Idle {
            return Err(refused(FlowRefusal::OperationChanged));
        }
        Ok(())
    }
}
