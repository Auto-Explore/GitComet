//! When Git Flow's setup and settings are offered, shared by the menu and the
//! command palette so the two agree.

use crate::view::GitFlowPopoverKind;
use crate::view::panels::GitFlowResume;
use gitcomet_core::git_flow::classify::{FlowRole, classify};
use gitcomet_core::git_flow::config::{FlowConfig, FlowProblem, TopicType};
use gitcomet_core::git_flow::next_action::{FlowAction, next_actions};
use gitcomet_core::git_flow::record::{FlowPause, PausedOperation};
use gitcomet_state::model::{Loadable, RepoState};

pub(in crate::view) const NO_COMMITS: &str = "Make the first commit, then set up Git Flow.";
pub(in crate::view) const NOT_SET_UP: &str = "Set up Git Flow first.";
pub(in crate::view) const NOT_FINISHABLE: &str = "Check out a branch Git Flow finishes first.";
pub(in crate::view) const COMMAND_PAUSED: &str = "Continue or abort the paused finish first.";
const NOTHING_PAUSED: &str = "No Git Flow finish is paused.";
const RECORD_UNREADABLE: &str = "The paused finish can't be read. Abort to discard it.";

/// An unborn repository lists no branch; a list still loading counts as one.
pub(in crate::view) fn has_commits(repo: &RepoState) -> bool {
    !matches!(&repo.branches, Loadable::Ready(branches) if branches.is_empty())
}

/// The repository's Git Flow settings, once loaded and when it uses Git Flow.
pub(in crate::view) fn flow_config(repo: &RepoState) -> Option<&FlowConfig> {
    match &repo.git_flow {
        Loadable::Ready(snapshot) => snapshot.config.as_ref(),
        _ => None,
    }
}

/// The local branch names, and the names of `remote`'s branches without the
/// remote prefix.
pub(in crate::view) fn branch_names<'a>(
    repo: &'a RepoState,
    remote: &'a str,
) -> (
    impl Iterator<Item = &'a str> + 'a,
    impl Iterator<Item = &'a str> + 'a,
) {
    let local = repo
        .branches
        .ready()
        .into_iter()
        .flat_map(|branches| branches.iter().map(|branch| branch.name.as_str()));
    let remote = repo
        .remote_branches
        .ready()
        .into_iter()
        .flat_map(move |branches| {
            branches
                .iter()
                .filter(move |branch| branch.remote == remote)
                .map(|branch| branch.name.as_str())
        });
    (local, remote)
}

/// The checked-out branch; `None` when HEAD is detached or not loaded.
pub(in crate::view) fn checked_out_branch(repo: &RepoState) -> Option<&str> {
    repo.head_branch
        .ready()
        .map(String::as_str)
        .filter(|_| !crate::view::head_is_detached(repo))
}

/// A Git Flow command paused in this worktree, or paused state that can't
/// be read, which only Abort can clear.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum GitFlowPause<'a> {
    Paused {
        /// `None` for git-flow AVH's, which records only the target.
        branch: Option<&'a str>,
        target: Option<&'a str>,
        /// Continue, or Retry push once every local step is done and only
        /// the push failed.
        resume: GitFlowResume,
        /// Another tool's, which records nothing to put back.
        foreign: bool,
    },
    Unreadable(&'a str),
}

pub(in crate::view) fn git_flow_pause(repo: &RepoState) -> Option<GitFlowPause<'_>> {
    let Loadable::Ready(snapshot) = &repo.git_flow else {
        return None;
    };
    let paused = match &snapshot.paused {
        Some(PausedOperation::Own { command, pause }) => GitFlowPause::Paused {
            branch: Some(command.branch()),
            target: None,
            resume: if *pause == Some(FlowPause::Push) {
                GitFlowResume::RetryPush
            } else {
                GitFlowResume::Continue
            },
            foreign: false,
        },
        Some(PausedOperation::GitFlowNext(state)) => GitFlowPause::Paused {
            branch: Some(&state.full_branch_name),
            target: Some(&state.parent_branch),
            resume: GitFlowResume::Continue,
            foreign: true,
        },
        Some(PausedOperation::Avh { target }) => GitFlowPause::Paused {
            branch: None,
            target: Some(target),
            resume: GitFlowResume::Continue,
            foreign: true,
        },
        None => {
            return snapshot.problems.iter().find_map(|problem| match problem {
                FlowProblem::StateFileUnreadable { message } => {
                    Some(GitFlowPause::Unreadable(message))
                }
                _ => None,
            });
        }
    };
    Some(paused)
}

/// A Git Flow command is paused in this worktree, or its record can't be
/// read.
pub(in crate::view) fn git_flow_paused(repo: &RepoState) -> bool {
    git_flow_pause(repo).is_some()
}

/// The branch's type and its name after the prefix, when Git Flow finishes
/// the branch.
pub(in crate::view) fn finishable_topic<'a>(
    config: &'a FlowConfig,
    branch: &'a str,
) -> Option<(&'a TopicType, &'a str)> {
    let FlowRole::Topic { topic, short_name } = classify(branch, config) else {
        return None;
    };
    next_actions(config, Some(branch), false)
        .recommended
        .contains(&FlowAction::Finish {
            branch: branch.to_owned(),
        })
        .then_some((topic, short_name))
}

/// The checked-out branch, when Git Flow finishes it.
pub(in crate::view) fn finishable_branch(repo: &RepoState) -> Option<&str> {
    let head = checked_out_branch(repo)?;
    finishable_topic(flow_config(repo)?, head).map(|_| head)
}

/// Why Finish Current Branch is off; `None` when it can run.
pub(in crate::view) fn finish_unavailable(repo: &RepoState) -> Option<&'static str> {
    if flow_config(repo).is_none() {
        Some(NOT_SET_UP)
    } else if git_flow_paused(repo) {
        Some(COMMAND_PAUSED)
    } else if finishable_branch(repo).is_none() {
        Some(NOT_FINISHABLE)
    } else {
        None
    }
}

/// Why Continue is off; `None` when a readable Git Flow command is paused.
pub(in crate::view) fn continue_unavailable(repo: &RepoState) -> Option<&'static str> {
    match git_flow_pause(repo) {
        None => Some(NOTHING_PAUSED),
        Some(GitFlowPause::Unreadable(_)) => Some(RECORD_UNREADABLE),
        Some(GitFlowPause::Paused { .. }) => None,
    }
}

/// Why Abort is off; `None` while anything is paused, readable or not.
pub(in crate::view) fn abort_unavailable(repo: &RepoState) -> Option<&'static str> {
    (!git_flow_paused(repo)).then_some(NOTHING_PAUSED)
}

/// The branch type a Start action starts; `None` for every other action.
pub(in crate::view) fn start_type(action: &FlowAction) -> Option<&str> {
    match action {
        FlowAction::Start { type_id } => Some(type_id),
        FlowAction::Finish { .. }
        | FlowAction::UpdateFromParent { .. }
        | FlowAction::Continue
        | FlowAction::Abort => None,
    }
}

/// The Start dialog on the first type the badge recommends starting here,
/// else on the first type.
pub(in crate::view) fn recommended_start(repo: &RepoState) -> Option<GitFlowPopoverKind> {
    let config = flow_config(repo)?;
    let actions = next_actions(config, checked_out_branch(repo), git_flow_paused(repo));
    let topic = actions
        .recommended
        .iter()
        .find_map(start_type)
        .and_then(|type_id| config.topics.iter().find(|topic| topic.id == type_id))
        .or(config.topics.first())?;
    Some(GitFlowPopoverKind::start(topic, String::new()))
}
