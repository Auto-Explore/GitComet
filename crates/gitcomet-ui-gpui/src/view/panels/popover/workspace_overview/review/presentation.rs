use gitcomet_core::workspace_sync::{BranchSyncPlan, BranchSyncResult, BranchSyncStatus};
use gitcomet_state::workspace_sync::{
    RepositoryStage, SyncPhase, SyncRepository, SyncRow, WorkspaceSync,
};

pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub(super) fn subtitle(sync: &WorkspaceSync) -> String {
    let n = sync.repositories.len();
    let totals = sync.totals();
    if sync.running() && sync.cancelled {
        return "Cancelling · finishing work already in progress".into();
    }
    let complete = |test: fn(&RepositoryStage) -> bool| {
        sync.repositories.iter().filter(|r| test(&r.stage)).count()
    };
    match sync.phase {
        SyncPhase::Discovering => format!(
            "Checking repositories · {} of {n}",
            complete(|s| !matches!(s, RepositoryStage::Waiting | RepositoryStage::Resolving))
        ),
        SyncPhase::Previewing => format!(
            "Fetching and checking branches · {} of {n}",
            complete(|s| matches!(s, RepositoryStage::Ready(_) | RepositoryStage::Failed(_)))
        ),
        SyncPhase::Review => format!(
            "Review updates · {} in {}",
            count(totals.branches, "branch", "branches"),
            count(n, "repository", "repositories")
        ),
        SyncPhase::Applying => {
            format!("Updating branches · {} of {}", totals.done, totals.selected)
        }
        SyncPhase::Finished if sync.cancelled && totals.done == 0 => "Preview cancelled".into(),
        SyncPhase::Finished => totals.label(),
    }
}

fn empty_confirmation(sync: &WorkspaceSync) -> (String, String) {
    let mut choices = sync.entries().filter_map(|(plan, _)| match plan.status {
        BranchSyncStatus::Recover { .. } => Some(("Recover", "Select a worktree to recover")),
        BranchSyncStatus::ManualRecovery { .. } => {
            Some(("Clear record", "Select a record only after manual repair"))
        }
        BranchSyncStatus::Ready(_) => Some(("Fast-forward", "No branches selected")),
        _ => None,
    });
    match choices.next() {
        Some(first) if choices.all(|choice| choice == first) => (first.0.into(), first.1.into()),
        _ => (
            "Apply selection".into(),
            "Select an action to continue".into(),
        ),
    }
}

pub(super) fn confirmation(sync: &WorkspaceSync, compact: bool) -> (String, String) {
    let mut branches = 0;
    let mut recoveries = 0;
    let mut records = 0;
    let mut checkouts = 0;
    let mut upstreams = 0;
    for plan in sync.selected() {
        match &plan.status {
            BranchSyncStatus::Recover { .. } => recoveries += 1,
            BranchSyncStatus::ManualRecovery { .. } => {
                records += 1;
                continue;
            }
            BranchSyncStatus::Ready(target) => {
                branches += 1;
                upstreams += usize::from(target.set_upstream);
            }
            _ => continue,
        }
        checkouts += plan.worktrees.len();
    }
    let action_label = |action: &str, n, one: &str, many: &str| {
        if compact {
            format!("{action} {n}")
        } else {
            format!("{action} {}", count(n, one, many))
        }
    };
    let label = match (branches, recoveries, records) {
        (0, 0, 0) => return empty_confirmation(sync),
        (n, 0, 0) => action_label("Fast-forward", n, "branch", "branches"),
        (0, n, 0) => action_label("Recover", n, "branch", "branches"),
        (0, 0, n) => action_label("Clear", n, "record", "records"),
        _ => action_label(
            "Apply",
            branches + recoveries + records,
            "selection",
            "selections",
        ),
    };
    let mut detail = match checkouts {
        0 => "No working files will change".into(),
        n => format!("Updates files in {}", count(n, "worktree", "worktrees")),
    };
    if upstreams > 0 {
        detail.push_str(&format!(
            " · Sets {}",
            count(upstreams, "upstream", "upstreams")
        ));
    }
    if records > 0 {
        detail = format!(
            "Clear {} only after manual repair · {detail}",
            count(records, "record", "records")
        );
    }
    (label, detail)
}

pub(super) fn group_status(repo: &SyncRepository, phase: SyncPhase) -> String {
    match &repo.stage {
        RepositoryStage::Waiting => "Waiting".into(),
        RepositoryStage::Resolving => "Checking…".into(),
        RepositoryStage::Resolved(_) => "Queued".into(),
        RepositoryStage::Fetching(_) => "Fetching…".into(),
        RepositoryStage::Failed(reason) => reason.clone(),
        RepositoryStage::Ready(preview) => {
            let totals = repo.totals();
            let chosen = totals.selected;
            match phase {
                SyncPhase::Review if repo.rows.is_empty() => "No local branches".into(),
                SyncPhase::Review => format!("{chosen} of {} selected", totals.branches),
                SyncPhase::Applying if chosen > 0 => {
                    format!("{} of {chosen} complete", totals.done)
                }
                SyncPhase::Finished if totals.branches + totals.issues > 0 => totals.label(),
                _ => count(preview.branches.len(), "branch", "branches"),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Quiet,
    Ready,
    Choice,
    Warning,
    Error,
}

pub(super) struct Description {
    pub title: String,
    pub detail: String,
    pub tone: Tone,
}

impl Description {
    fn new(title: impl Into<String>, detail: impl Into<String>, tone: Tone) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            tone,
        }
    }
    pub fn tooltip(&self) -> String {
        if self.detail.is_empty() {
            self.title.clone()
        } else {
            format!("{}\n{}", self.title, self.detail)
        }
    }
}

pub(super) fn describe(
    plan: &BranchSyncPlan,
    row: &SyncRow,
    phase: SyncPhase,
    running: bool,
) -> Description {
    use Tone::*;
    let text = |title: &str, detail: &str, tone| Description::new(title, detail, tone);
    let incoming = |n| count(n, "incoming commit", "incoming commits");
    if let Some(result) = &row.result {
        return match result {
            BranchSyncResult::Updated => {
                let detail = match &plan.status {
                    BranchSyncStatus::Ready(t) if t.set_upstream => {
                        format!("{} · Upstream set", count(t.incoming, "commit", "commits"))
                    }
                    BranchSyncStatus::Ready(t) => count(t.incoming, "commit", "commits"),
                    _ => String::new(),
                };
                Description::new("Fast-forwarded", detail, Ready)
            }
            BranchSyncResult::Skipped(reason) => text("Skipped", reason, Warning),
            BranchSyncResult::UpstreamFailed(reason) => {
                text("Updated · upstream not set", reason, Warning)
            }
            BranchSyncResult::RecoveryRequired(reason) => text("Recovery required", reason, Error),
            BranchSyncResult::Recovered => text("Recovered", "Files match the branch tip", Ready),
            BranchSyncResult::Acknowledged => {
                text("Recovery record cleared", "No files changed", Quiet)
            }
        };
    }
    if running {
        return text("Updating…", "", Choice);
    }
    if phase == SyncPhase::Applying && row.selected {
        return text("Queued", "", Quiet);
    }
    let finished = phase == SyncPhase::Finished;
    match &plan.status {
        BranchSyncStatus::Current => text("Up to date", "", Quiet),
        BranchSyncStatus::Ahead(n) => {
            Description::new("Ahead", count(*n, "local commit", "local commits"), Quiet)
        }
        BranchSyncStatus::Diverged(d) => Description::new(
            "Diverged",
            format!("{} ahead · {} behind", d.ahead, d.behind),
            Warning,
        ),
        BranchSyncStatus::Skipped(reason) => text("Skipped", reason, Warning),
        BranchSyncStatus::Recover {
            branch_advanced, ..
        } => text(
            "Recover worktree",
            if *branch_advanced {
                "Match the updated branch"
            } else {
                "Restore files to the original tip"
            },
            Warning,
        ),
        BranchSyncStatus::ManualRecovery { reason, .. } => {
            text("Clear after manual repair", reason, Warning)
        }
        BranchSyncStatus::Ready(target) if finished => {
            Description::new("Not selected", incoming(target.incoming), Quiet)
        }
        BranchSyncStatus::Ready(target) => {
            if target.set_upstream {
                Description::new(
                    "Set upstream and fast-forward",
                    incoming(target.incoming),
                    Choice,
                )
            } else {
                Description::new(
                    "Fast-forward",
                    incoming(target.incoming),
                    if row.selected { Ready } else { Quiet },
                )
            }
        }
    }
}
