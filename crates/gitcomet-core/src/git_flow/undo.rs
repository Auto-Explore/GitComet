//! When the last finish in a worktree can be undone: it pushed nothing,
//! removed no worktree, no other Git Flow command has run here since, and
//! every branch it moved is still where it left it.

use crate::domain::CommitId;
use crate::git_flow::plan::{FlowCommand, FlowPlan, FlowStep};
use crate::git_flow::record::{BranchPosition, FlowOperationRecord};
use std::path::PathBuf;

/// The finish Undo would reverse, as its record keeps it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FinishUndo {
    pub restoring: bool,
    /// The finished branch, which Undo recreates and checks out.
    pub branch: String,
    /// Each branch the finish moved, deleted or created.
    pub moved: Vec<BranchPosition>,
    /// The tag the finish created, which Undo deletes.
    pub tag: Option<String>,
}

/// Why Undo is not offered.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UndoWithheld {
    #[error("There is no Git Flow finish to undo in this worktree.")]
    NoFinish,
    #[error("The finish pushed to the remote, so Undo can't take it back.")]
    Pushed,
    #[error(
        "The finish removed the branch's worktree at {}, which Undo can't bring back.",
        .0.display()
    )]
    RemovedWorktree(PathBuf),
    #[error("{branch} moved after the finish, so Undo would lose its new commits.")]
    Moved { branch: String },
}

impl UndoWithheld {
    /// The reason in one line without names, for a place that shows a fixed
    /// text, such as the palette.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NoFinish => "There is no Git Flow finish to undo.",
            Self::Pushed => "The finish pushed to the remote.",
            Self::RemovedWorktree(_) => "The finish removed the branch's worktree.",
            Self::Moved { .. } => "A branch the finish moved has moved since.",
        }
    }
}

impl FinishUndo {
    /// The completed finish a record holds. Any other command's record
    /// replaced the finish's, so a newer command withholds Undo too.
    pub fn of(record: &FlowOperationRecord) -> Result<Self, UndoWithheld> {
        let FlowCommand::Finish { branch, .. } = &record.plan.command else {
            return Err(UndoWithheld::NoFinish);
        };
        if record.is_unfinished() {
            return Err(UndoWithheld::NoFinish);
        }
        if record.pushed {
            return Err(UndoWithheld::Pushed);
        }
        if let Some(path) = &record.removed_worktree {
            return Err(UndoWithheld::RemovedWorktree(path.clone()));
        }
        Ok(Self {
            restoring: record.restoring.is_some(),
            branch: branch.clone(),
            moved: record.moved_positions().cloned().collect(),
            tag: record.created_tag.as_ref().map(|tag| tag.name.clone()),
        })
    }

    /// Whether a finish running `plan` leaves something Undo can reverse:
    /// it neither pushes nor removes the branch's worktree.
    pub fn offered_after(plan: &FlowPlan) -> bool {
        matches!(plan.command, FlowCommand::Finish { .. })
            && !plan.steps.iter().any(|step| {
                matches!(
                    step,
                    FlowStep::Push { .. } | FlowStep::RemoveWorktree { .. }
                )
            })
    }

    /// The first moved branch whose tip, as `tip` reads it, is no longer
    /// where the finish left it.
    pub fn moved_since<'a>(
        &self,
        tip: impl Fn(&str) -> Option<&'a CommitId>,
    ) -> Result<(), UndoWithheld> {
        match self
            .moved
            .iter()
            .find(|position| tip(&position.branch) != position.current.as_ref())
        {
            Some(position) => Err(UndoWithheld::Moved {
                branch: position.branch.clone(),
            }),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::CommitId;
    use crate::git_flow::plan::{FlowCommand, FlowPlan, FlowStep};
    use crate::git_flow::record::{FlowOperationRecord, FlowPause};
    use crate::git_flow::undo::{FinishUndo, UndoWithheld};
    use std::path::PathBuf;

    fn id(fill: char) -> CommitId {
        CommitId(fill.to_string().repeat(40).into())
    }

    fn finished(command: FlowCommand) -> FlowOperationRecord {
        let plan = FlowPlan {
            command,
            steps: vec![FlowStep::DeleteBranch {
                branch: "feature/x".to_owned(),
            }],
            reads: Vec::new(),
        };
        let mut record = FlowOperationRecord::new(
            plan,
            vec![
                ("develop".to_owned(), id('a')),
                ("main".to_owned(), id('m')),
                ("feature/x".to_owned(), id('f')),
            ],
        );
        record.next_step = 1;
        record.branches[0].current = Some(id('b'));
        record.branches[2].current = None;
        record
    }

    fn finish() -> FlowCommand {
        FlowCommand::Finish {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
            worktree: None,
        }
    }

    #[test]
    fn test_a_completed_finish_offers_undo_of_the_branches_it_moved() {
        let undo = FinishUndo::of(&finished(finish())).unwrap();
        assert_eq!(undo.branch, "feature/x");
        assert_eq!(
            undo.moved
                .iter()
                .map(|position| position.branch.as_str())
                .collect::<Vec<_>>(),
            ["develop", "feature/x"]
        );
    }

    #[test]
    fn test_undo_is_withheld_after_a_push_a_removed_worktree_or_another_command() {
        let mut pushed = finished(finish());
        pushed.pushed = true;
        assert_eq!(FinishUndo::of(&pushed), Err(UndoWithheld::Pushed));

        let mut removed = finished(finish());
        removed.removed_worktree = Some(PathBuf::from("/w/feature-x"));
        assert_eq!(
            FinishUndo::of(&removed),
            Err(UndoWithheld::RemovedWorktree(PathBuf::from("/w/feature-x")))
        );

        let started = finished(FlowCommand::Start {
            type_id: "feature".to_owned(),
            branch: "feature/y".to_owned(),
        });
        assert_eq!(FinishUndo::of(&started), Err(UndoWithheld::NoFinish));

        let mut paused = finished(finish());
        paused.pause = Some(FlowPause::Push);
        assert_eq!(FinishUndo::of(&paused), Err(UndoWithheld::NoFinish));
    }

    #[test]
    fn test_undo_is_offered_after_a_finish_that_neither_pushes_nor_removes_a_worktree() {
        let record = finished(finish());
        assert!(FinishUndo::offered_after(&record.plan));

        let mut pushing = record.plan.clone();
        pushing.steps.push(FlowStep::Push {
            remote: "origin".to_owned(),
            branches: Vec::new(),
            tag: None,
            delete: None,
        });
        assert!(!FinishUndo::offered_after(&pushing));

        let mut removing = record.plan.clone();
        removing.steps.push(FlowStep::RemoveWorktree {
            branch: "feature/x".to_owned(),
            path: PathBuf::from("/w/feature-x"),
        });
        assert!(!FinishUndo::offered_after(&removing));

        let started = finished(FlowCommand::Start {
            type_id: "feature".to_owned(),
            branch: "feature/y".to_owned(),
        });
        assert!(!FinishUndo::offered_after(&started.plan));
    }

    #[test]
    fn test_a_branch_moved_since_the_finish_withholds_undo() {
        let undo = FinishUndo::of(&finished(finish())).unwrap();
        let (b, c, f) = (id('b'), id('c'), id('f'));
        assert_eq!(
            undo.moved_since(|branch| (branch == "develop").then_some(&b)),
            Ok(())
        );
        assert_eq!(
            undo.moved_since(|branch| (branch == "develop").then_some(&c)),
            Err(UndoWithheld::Moved {
                branch: "develop".to_owned()
            })
        );
        assert_eq!(
            undo.moved_since(|branch| match branch {
                "develop" => Some(&b),
                "feature/x" => Some(&f),
                _ => None,
            }),
            Err(UndoWithheld::Moved {
                branch: "feature/x".to_owned()
            })
        );
    }
}
