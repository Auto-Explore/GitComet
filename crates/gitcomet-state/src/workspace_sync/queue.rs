use super::{
    BranchSyncResult, BranchSyncStatus, CancellationToken, RepoId, RepositoryStage, SyncAction,
    SyncCompletion, SyncEffect, SyncFetchMode, SyncJob, SyncPhase, SyncReply, SyncRepository,
    SyncRow, SyncTab, WorkspaceSync, selectable, tracked_update,
};
use crate::workspace_overview::{MAX_IN_FLIGHT, short_error};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::Arc;

impl WorkspaceSync {
    pub(crate) fn new(generation: u64, tabs: impl IntoIterator<Item = SyncTab>) -> Self {
        let repositories = tabs
            .into_iter()
            .map(|tab| SyncRepository {
                id: tab.repo_id,
                tabs: vec![tab],
                stage: RepositoryStage::Waiting,
                rows: Vec::new(),
                applying: None,
                closed: false,
                cancellation: CancellationToken::new(),
            })
            .collect();
        Self {
            generation,
            phase: SyncPhase::Discovering,
            repositories,
            cancelled: false,
        }
    }

    fn group(&mut self) {
        let mut groups = Vec::<SyncRepository>::new();
        let mut keys = FxHashMap::<PathBuf, usize>::default();
        for mut repo in self.repositories.drain(..) {
            if let RepositoryStage::Resolved(common) = &repo.stage {
                if let Some(&index) = keys.get(common) {
                    let group = &mut groups[index];
                    if repo.representative().live && !group.representative().live {
                        group.id = repo.id;
                        group.tabs.insert(0, repo.tabs.remove(0));
                    } else {
                        group.tabs.extend(repo.tabs);
                    }
                    continue;
                }
                keys.insert(common.clone(), groups.len());
            }
            groups.push(repo);
        }
        self.repositories = groups;
    }

    pub(crate) fn pump(&mut self) -> Vec<SyncEffect> {
        let mut jobs = Vec::new();
        while self.running() {
            let mut active = self.repositories.iter().filter(|r| r.running()).count();
            let mut writing_files = self.repositories.iter().any(|r| {
                r.applying.is_some_and(|i| {
                    r.preview()
                        .is_some_and(|p| !p.branches[i].worktrees.is_empty())
                })
            });
            for repo in &mut self.repositories {
                if self.cancelled || active >= MAX_IN_FLIGHT {
                    break;
                }
                if repo.running() || repo.closed {
                    continue;
                }
                let Some(job) = repo.next(self.phase, &mut writing_files) else {
                    continue;
                };
                jobs.push(SyncEffect {
                    cancellation: repo.cancellation.clone(),
                    generation: self.generation,
                    repo_id: repo.id,
                    workdir: repo.representative().workdir.clone(),
                    job,
                });
                active += 1;
            }
            if active != 0 {
                break;
            }
            self.phase = match self.phase {
                _ if self.cancelled => SyncPhase::Finished,
                SyncPhase::Discovering => {
                    self.group();
                    SyncPhase::Previewing
                }
                SyncPhase::Previewing => SyncPhase::Review,
                _ => SyncPhase::Finished,
            };
        }
        jobs
    }

    pub(crate) fn complete(&mut self, reply: SyncReply) -> bool {
        if reply.generation != self.generation {
            return false;
        }
        let Some(repo) = self.repositories.iter_mut().find(|r| r.id == reply.repo_id) else {
            return false;
        };
        match (&repo.stage, reply.completion) {
            (RepositoryStage::Resolving, SyncCompletion::Resolved(result)) => {
                repo.stage = match result {
                    Ok(common) => RepositoryStage::Resolved(common),
                    Err(error) => RepositoryStage::Failed(short_error(&error)),
                };
            }
            (RepositoryStage::Fetching(common), SyncCompletion::Previewed(result)) => {
                repo.stage = match result {
                    Ok(p) if p.common_dir == *common => {
                        repo.rows = p
                            .branches
                            .iter()
                            .map(|plan| SyncRow {
                                selected: tracked_update(plan) && !self.cancelled,
                                result: None,
                            })
                            .collect();
                        RepositoryStage::Ready(p)
                    }
                    Ok(_) => RepositoryStage::Failed("Repository changed during preview.".into()),
                    Err(error) => RepositoryStage::Failed(short_error(&error)),
                };
            }
            (RepositoryStage::Ready(_), SyncCompletion::Applied { index, result })
                if repo.applying == Some(index) =>
            {
                repo.applying = None;
                repo.rows[index].result = Some(
                    result.unwrap_or_else(|error| BranchSyncResult::Skipped(short_error(&error))),
                );
            }
            _ => return false,
        }
        if repo.closed {
            repo.stop("Closed during synchronization", self.phase);
        } else if self.cancelled {
            repo.stop("Cancelled", self.phase);
        }
        true
    }

    pub(crate) fn change(&mut self, action: SyncAction) {
        if let SyncAction::Cancel { generation } = action {
            if self.generation == generation && self.running() {
                self.cancelled = true;
                for repo in &mut self.repositories {
                    repo.stop("Cancelled", self.phase);
                }
            }
            return;
        }
        if self.phase != SyncPhase::Review {
            return;
        }
        match action {
            SyncAction::Toggle {
                generation,
                repo_id,
                index,
            } if generation == self.generation => {
                if let Some(repo) = self.repositories.iter_mut().find(|r| r.id == repo_id)
                    && repo
                        .preview()
                        .and_then(|p| p.branches.get(index))
                        .is_some_and(selectable)
                {
                    repo.rows[index].selected = !repo.rows[index].selected;
                }
            }
            SyncAction::ToggleSafe {
                generation,
                repo_id,
            } if generation == self.generation => {
                let selection = self.safe_selection(repo_id);
                let select = selection.selected < selection.available;
                for repo in &mut self.repositories {
                    if repo_id.is_none_or(|id| id == repo.id)
                        && let RepositoryStage::Ready(p) = &repo.stage
                    {
                        for (row, plan) in repo.rows.iter_mut().zip(&p.branches) {
                            if tracked_update(plan) {
                                row.selected = select;
                            }
                        }
                    }
                }
            }
            SyncAction::Apply {
                generation,
                selected,
                unsaved,
            } if generation == self.generation
                && !selected.is_empty()
                && selected == self.selected_rows() =>
            {
                for repo in &mut self.repositories {
                    if let RepositoryStage::Ready(p) = &repo.stage {
                        for (row, plan) in repo.rows.iter_mut().zip(&p.branches) {
                            if row.selected
                                && plan.worktrees.iter().any(|path| unsaved.contains(path))
                                && !matches!(plan.status, BranchSyncStatus::ManualRecovery { .. })
                            {
                                row.result = Some(BranchSyncResult::Skipped(
                                    "This worktree has unsaved editor changes.".into(),
                                ));
                            }
                        }
                    }
                }
                self.phase = SyncPhase::Applying;
            }
            _ => {}
        }
    }

    pub(crate) fn forget(&mut self, id: RepoId) {
        for repo in &mut self.repositories {
            if repo.tabs.len() > 1 {
                repo.tabs.retain(|tab| tab.repo_id != id);
            } else if repo.representative().repo_id == id {
                repo.closed = true;
                repo.stop("Repository closed", self.phase);
            }
        }
    }
}

impl SyncRepository {
    fn next(&mut self, phase: SyncPhase, writing_files: &mut bool) -> Option<SyncJob> {
        match (phase, &self.stage) {
            (SyncPhase::Discovering, RepositoryStage::Waiting) => {
                self.stage = RepositoryStage::Resolving;
                Some(SyncJob::Resolve)
            }
            (SyncPhase::Previewing, RepositoryStage::Resolved(common)) => {
                let common_dir = common.clone();
                let mode = if self.representative().live {
                    SyncFetchMode::Interactive
                } else {
                    SyncFetchMode::Background
                };
                self.stage = RepositoryStage::Fetching(common_dir.clone());
                Some(SyncJob::Preview { common_dir, mode })
            }
            (SyncPhase::Applying, RepositoryStage::Ready(preview)) => {
                let index = self
                    .rows
                    .iter()
                    .position(|row| row.selected && row.result.is_none())?;
                if !preview.branches[index].worktrees.is_empty() {
                    if *writing_files {
                        return None;
                    }
                    *writing_files = true;
                }
                self.applying = Some(index);
                Some(SyncJob::Apply {
                    preview: Arc::clone(preview),
                    index,
                })
            }
            _ => None,
        }
    }

    fn stop(&mut self, reason: &str, phase: SyncPhase) {
        self.cancellation.cancel();
        if let RepositoryStage::Ready(_) = self.stage {
            for (index, row) in self.rows.iter_mut().enumerate() {
                if phase == SyncPhase::Previewing {
                    row.selected = false;
                } else if phase == SyncPhase::Applying
                    && Some(index) != self.applying
                    && row.selected
                    && row.result.is_none()
                {
                    row.result = Some(BranchSyncResult::Skipped(reason.into()));
                }
            }
        }
        if !self.running()
            && (!matches!(
                self.stage,
                RepositoryStage::Ready(_) | RepositoryStage::Failed(_)
            ) || (self.closed && !matches!(phase, SyncPhase::Applying | SyncPhase::Finished)))
        {
            self.stage = RepositoryStage::Failed(reason.into());
            self.rows.clear();
        }
    }
}
