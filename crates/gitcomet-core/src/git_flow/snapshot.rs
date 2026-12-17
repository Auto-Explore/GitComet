//! What the store keeps about a repository's Git Flow setup.

use crate::git_flow::config::{FlowConfig, FlowProblem};
use crate::git_flow::inputs::{GitFlowInputs, SharedFlowFile};
use crate::git_flow::record::{FlowOperationRecord, PausedOperation};
use crate::git_flow::shared::{SharedDifference, auto_init, shared_diff};
use crate::git_flow::undo::FinishUndo;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GitFlowSnapshot {
    /// `None` when the repository does not use Git Flow.
    pub config: Option<FlowConfig>,
    pub problems: Vec<FlowProblem>,
    /// The finish paused in this worktree, which Continue and Abort act on.
    pub paused: Option<PausedOperation>,
    /// The readable `.gitflow`; `None` when there is none.
    pub shared: Option<SharedSettings>,
    /// `Some(trust)` when `.gitflow` is to be copied as the repository opens.
    pub auto_init: Option<bool>,
    /// The last finish here, which Undo reverses while none of the branches
    /// it moved has moved since.
    pub undo: Option<FinishUndo>,
}

/// What the committed `.gitflow` holds against the clone's settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SharedSettings {
    /// The file's settings, for Setup's "From .gitflow" preset; `None` when
    /// they set nothing up.
    pub config: Option<FlowConfig>,
    pub differences: Vec<SharedDifference>,
}

impl GitFlowSnapshot {
    /// A command paused here holds Git's operation in progress, so Git's
    /// Continue and Abort act on it and its controls replace Git's.
    pub fn holds_git_operation(&self) -> bool {
        self.paused
            .as_ref()
            .is_some_and(PausedOperation::holds_git_operation)
    }

    pub fn from_inputs(inputs: &GitFlowInputs) -> Self {
        let parsed = FlowConfig::parse(&inputs.config);
        let mut problems = parsed.problems;
        if let SharedFlowFile::Unreadable(message) = &inputs.shared_file {
            problems.push(FlowProblem::SharedFileUnreadable {
                message: message.clone(),
            });
        }
        let paused =
            PausedOperation::from_state_files(&inputs.state_files).unwrap_or_else(|unreadable| {
                problems.push(FlowProblem::StateFileUnreadable {
                    message: unreadable.message,
                });
                None
            });
        let shared = match &inputs.shared_file {
            SharedFlowFile::Present(file) => Some(SharedSettings {
                config: FlowConfig::parse(file).config,
                differences: shared_diff(&inputs.config, file),
            }),
            SharedFlowFile::Absent | SharedFlowFile::Unreadable(_) => None,
        };
        Self {
            config: parsed.config,
            problems,
            paused,
            shared,
            auto_init: auto_init(inputs),
            undo: inputs
                .state_files
                .own_operation
                .as_deref()
                .and_then(|bytes| FlowOperationRecord::parse(bytes).ok())
                .and_then(|record| FinishUndo::of(&record).ok()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::CommitId;
    use crate::git_flow::config::{FlowProblem, FlowSource};
    use crate::git_flow::inputs::{ConfigEntry, FlowStateFiles, GitFlowInputs, SharedFlowFile};
    use crate::git_flow::plan::{FlowCommand, FlowPlan};
    use crate::git_flow::record::{FlowOperationRecord, PausedOperation};
    use crate::git_flow::snapshot::GitFlowSnapshot;

    #[test]
    fn test_from_inputs_parses_config_and_the_paused_operation() {
        let snapshot = GitFlowSnapshot::from_inputs(&GitFlowInputs {
            config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
            core_hooks_path: None,
            shared_file: SharedFlowFile::Unreadable("bad line 3".to_owned()),
            state_files: FlowStateFiles {
                own_operation: None,
                next_merge: None,
                avh_merge_base: Some(b"develop\n".to_vec()),
            },
        });
        assert_eq!(
            snapshot.config.map(|config| config.source),
            Some(FlowSource::Avh)
        );
        assert_eq!(
            snapshot.problems,
            [FlowProblem::SharedFileUnreadable {
                message: "bad line 3".to_owned()
            }]
        );
        assert_eq!(
            snapshot.paused,
            Some(PausedOperation::Avh {
                target: "develop".to_owned()
            })
        );
    }

    #[test]
    fn test_an_unreadable_state_file_is_a_problem_not_a_pause() {
        let snapshot = GitFlowSnapshot::from_inputs(&GitFlowInputs {
            state_files: FlowStateFiles {
                own_operation: Some(b"{".to_vec()),
                ..FlowStateFiles::default()
            },
            ..GitFlowInputs::default()
        });
        assert_eq!(snapshot.paused, None);
        assert!(matches!(
            snapshot.problems.as_slice(),
            [FlowProblem::StateFileUnreadable { .. }]
        ));
    }

    #[test]
    fn test_a_completed_finish_record_offers_undo() {
        let record = FlowOperationRecord::new(
            FlowPlan {
                command: FlowCommand::Finish {
                    type_id: "feature".to_owned(),
                    branch: "feature/x".to_owned(),
                    worktree: None,
                },
                steps: Vec::new(),
                reads: Vec::new(),
            },
            vec![("develop".to_owned(), CommitId("a".repeat(40).into()))],
        );
        let snapshot = GitFlowSnapshot::from_inputs(&GitFlowInputs {
            state_files: FlowStateFiles {
                own_operation: Some(record.to_json().unwrap().into_bytes()),
                ..FlowStateFiles::default()
            },
            ..GitFlowInputs::default()
        });
        assert_eq!(snapshot.paused, None);
        assert_eq!(
            snapshot.undo.map(|undo| undo.branch),
            Some("feature/x".to_owned())
        );
    }
}
