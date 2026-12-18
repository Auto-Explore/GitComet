use gitcomet_core::git_flow::facts::FlowFacts;
use gitcomet_core::git_flow::plan::{FlowPlan, FlowStep};
use gitcomet_core::git_flow::preflight::{FlowCheck, FlowPrediction};
use std::path::PathBuf;

pub(super) struct Warning {
    pub(super) title: String,
    pub(super) detail: String,
}

impl Warning {
    pub(super) fn fetch(remote: &str) -> Self {
        Self {
            title: format!("Couldn't fetch from {remote}"),
            detail: "The plan uses local information. New commits or branches on the remote may be missing. Check the command log for the fetch error.".to_owned(),
        }
    }

    pub(super) fn unavailable(reason: &str) -> Self {
        Self {
            title: "Couldn't check for conflicts".to_owned(),
            detail: diagnostic(reason),
        }
    }
}

fn diagnostic(reason: &str) -> String {
    let line = reason
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("Git returned no details.");
    let mut text: String = line.chars().take(240).collect();
    if text.len() < line.len() {
        text.push('…');
    }
    text
}

fn conflict_files(paths: &[PathBuf]) -> String {
    let mut files = paths
        .iter()
        .take(5)
        .map(|path| path.to_string_lossy().replace(['\n', '\r'], " "))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > 5 {
        files.push_str(&format!(" and {} more", paths.len() - 5));
    }
    files
}

pub(super) fn check_warnings(
    plan: &FlowPlan,
    checks: &[FlowCheck],
    predictions: &[FlowPrediction],
) -> Vec<Warning> {
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut first_conflict = 0;
    for (check, prediction) in checks.iter().zip(predictions) {
        let step = &plan.steps[check.step];
        let number = check.step + 1;
        let action = || format!("Step {number} · {}", step.describe());
        let warning = match prediction {
            FlowPrediction::Clean => continue,
            FlowPrediction::Conflicts { paths, commit } => {
                if conflicts.is_empty() {
                    first_conflict = warnings.len();
                }
                let mut detail = action();
                if let Some(commit) = commit {
                    detail.push_str(&format!(" at commit {}", commit.short()));
                }
                if !paths.is_empty() {
                    detail.push_str(&format!("\nPossible conflict in {}", conflict_files(paths)));
                }
                conflicts.push((number, detail));
                continue;
            }
            FlowPrediction::DependsOnResolution => Warning {
                title: "A later merge could not be checked".to_owned(),
                detail: format!("{} depends on the result of an earlier step.", action()),
            },
            FlowPrediction::CannotFastForward => Warning {
                title: "Fast-forward only will fail".to_owned(),
                detail: format!(
                    "{} needs a merge commit or a rebase because the branches have diverged.",
                    action()
                ),
            },
            FlowPrediction::Unavailable(reason) if matches!(step, FlowStep::AddWorktree { .. }) => {
                Warning {
                    title: format!("Step {number} · Check the new worktree folder"),
                    detail: reason.clone(),
                }
            }
            FlowPrediction::Unavailable(reason) => Warning {
                title: match step {
                    FlowStep::FastForward { branch, .. } => {
                        format!("Check the worktree before fast-forwarding {branch}")
                    }
                    _ => "Couldn't check for conflicts".to_owned(),
                },
                detail: format!("{}\n{}", action(), diagnostic(reason)),
            },
        };
        warnings.push(warning);
    }
    if let Some((first, _)) = conflicts.first() {
        let title = match conflicts.len() {
            1 => format!("Possible conflicts at step {first}"),
            n => format!("Possible conflicts in {n} steps"),
        };
        let location = plan
            .command
            .finish_worktree()
            .map(|path| format!(" in {}", path.display()))
            .unwrap_or_default();
        let mut detail = conflicts
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n\n");
        detail.push_str(&format!("\n\nIf Git pauses, earlier steps may have run. Resolve conflicts{location} and choose Continue, or choose Abort."));
        warnings.insert(first_conflict, Warning { title, detail });
    }
    warnings
}

fn stale_branch_warning(plan: &FlowPlan, branch: &str, remote: &str) -> Warning {
    let pushes = plan.steps.iter().any(|step| {
        matches!(step, FlowStep::Push { remote: destination, branches, .. }
            if destination == remote && branches.iter().any(|pushed| pushed.branch == branch))
    });
    if pushes {
        Warning {
            title: format!("Pushing {branch} could overwrite commits on {remote}/{branch}"),
            detail: format!(
                "The local branch is missing remote commits. Git Flow can replace them when it pushes. Cancel and fast-forward {branch} first, or turn off Push."
            ),
        }
    } else {
        Warning {
            title: format!("{branch} is missing commits from {remote}/{branch}"),
            detail: format!(
                "This plan uses the local version of {branch}. Update it first to include the remote changes."
            ),
        }
    }
}

pub(super) fn plan_warnings(plan: &FlowPlan, facts: &FlowFacts, remote: &str) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for read in &plan.reads {
        let branch = &read.branch;
        let Some(copy) = facts.branch(branch).and_then(|local| local.remote.as_ref()) else {
            continue;
        };
        if copy.divergence.behind > 0
            && !plan.steps.iter().any(
                |step| matches!(step, FlowStep::FastForward { branch: name, .. } if name == branch),
            )
        {
            warnings.push(stale_branch_warning(plan, branch, remote));
        }
    }
    for step in &plan.steps {
        match step {
            FlowStep::Rebase { branch, .. } if facts.remote_branch(branch).is_some() => {
                warnings.push(Warning {
                    title: format!("{branch} is already on {remote}"),
                    detail: "Rebasing can rewrite commits other people use. Coordinate with them before force-pushing the rebased branch.".to_owned(),
                });
            }
            FlowStep::RemoveWorktree { path, .. } => warnings.push(Warning {
                title: "This will remove a worktree".to_owned(),
                detail: format!(
                    "Git will remove {}. Aborting Git Flow won't recreate this worktree.",
                    path.display()
                ),
            }),
            _ => {}
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::git_flow::plan::{FlowCommand, PushBranch};

    #[test]
    fn only_a_push_of_the_stale_branch_warns_about_replacing_remote_commits() {
        let plan = FlowPlan {
            command: FlowCommand::Integrate {
                branch: "develop".into(),
                into: "main".into(),
            },
            steps: vec![FlowStep::Push {
                remote: "origin".into(),
                branches: vec![PushBranch {
                    allow_non_fast_forward: false,
                    branch: "main".into(),
                    expected: None,
                }],
                tag: None,
                delete: None,
            }],
            reads: vec![],
        };
        assert!(
            stale_branch_warning(&plan, "main", "origin")
                .title
                .contains("overwrite commits on origin/main")
        );
        assert!(
            stale_branch_warning(&plan, "develop", "origin")
                .title
                .contains("missing commits")
        );
    }
}
