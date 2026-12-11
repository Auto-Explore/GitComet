//! What the store keeps about a repository's Git Flow setup.

use crate::git_flow::config::{FlowConfig, FlowProblem};
use crate::git_flow::inputs::{GitFlowInputs, SharedFlowFile};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GitFlowSnapshot {
    /// `None` when the repository does not use Git Flow.
    pub config: Option<FlowConfig>,
    pub problems: Vec<FlowProblem>,
    pub state_files: FlowStateFilePresence,
}

/// Which records of a paused Git Flow operation exist.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FlowStateFilePresence {
    pub own_operation: bool,
    pub next_merge: bool,
    pub avh_merge_base: bool,
}

impl GitFlowSnapshot {
    pub fn from_inputs(inputs: &GitFlowInputs) -> Self {
        let parsed = FlowConfig::parse(&inputs.config);
        let mut problems = parsed.problems;
        if let SharedFlowFile::Unreadable(message) = &inputs.shared_file {
            problems.push(FlowProblem::SharedFileUnreadable {
                message: message.clone(),
            });
        }
        let files = &inputs.state_files;
        Self {
            config: parsed.config,
            problems,
            state_files: FlowStateFilePresence {
                own_operation: files.own_operation.is_some(),
                next_merge: files.next_merge.is_some(),
                avh_merge_base: files.avh_merge_base.is_some(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::git_flow::config::{FlowProblem, FlowSource};
    use crate::git_flow::inputs::{ConfigEntry, FlowStateFiles, GitFlowInputs, SharedFlowFile};
    use crate::git_flow::snapshot::{FlowStateFilePresence, GitFlowSnapshot};

    #[test]
    fn test_from_inputs_parses_config_and_notes_files() {
        let snapshot = GitFlowSnapshot::from_inputs(&GitFlowInputs {
            config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
            core_hooks_path: None,
            shared_file: SharedFlowFile::Unreadable("bad line 3".to_owned()),
            state_files: FlowStateFiles {
                own_operation: None,
                next_merge: Some(b"{}".to_vec()),
                avh_merge_base: Some(Vec::new()),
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
            snapshot.state_files,
            FlowStateFilePresence {
                own_operation: false,
                next_merge: true,
                avh_merge_base: true,
            }
        );
    }
}
