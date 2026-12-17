//! When Git Flow's setup and settings are offered, shared by the menu and the
//! command palette so the two agree.

use crate::view::GitFlowPopoverKind;
use crate::view::panels::GitFlowResume;
use gitcomet_core::git_flow::classify::{FlowRole, classify};
use gitcomet_core::git_flow::config::{FlowConfig, FlowProblem, TopicType};
use gitcomet_core::git_flow::integrate::integrate_parent;
use gitcomet_core::git_flow::next_action::{FlowAction, next_actions};
use gitcomet_core::git_flow::plan::FlowCommand;
use gitcomet_core::git_flow::record::{FlowPause, PausedOperation};
use gitcomet_core::git_flow::undo::{FinishUndo, UndoWithheld};
use gitcomet_state::model::{Loadable, RepoState};

pub(in crate::view) const NO_COMMITS: &str = "Make the first commit, then set up Git Flow.";
pub(in crate::view) const NOT_SET_UP: &str = "Set up Git Flow first.";
pub(in crate::view) const NOT_FINISHABLE: &str = "Check out a branch Git Flow finishes first.";
const NOT_INTEGRABLE: &str = "Check out a base branch that has a parent first.";
pub(in crate::view) const COMMAND_PAUSED: &str =
    "Continue or abort the paused Git Flow command first.";
const NOTHING_PAUSED: &str = "No Git Flow command is paused.";
const RECORD_UNREADABLE: &str = "The paused Git Flow command can't be read. Abort to discard it.";
const ABORT_UNFINISHED: &str = "An abort stopped part-way. Choose Abort again to finish it.";
const CONFLICTS_LEFT: &str = "Resolve all conflicts before continuing";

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

/// Which command paused, for the words the controls and menus use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum PausedCommand {
    Start,
    Finish,
    Update,
    Integrate,
}

impl PausedCommand {
    fn of(command: &FlowCommand) -> Self {
        match command {
            FlowCommand::Start { .. } => Self::Start,
            FlowCommand::Finish { .. } => Self::Finish,
            FlowCommand::Update { .. } => Self::Update,
            FlowCommand::Integrate { .. } => Self::Integrate,
        }
    }

    /// "Continue finish", "Abort update".
    pub(in crate::view) fn noun(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Finish => "finish",
            Self::Update => "update",
            Self::Integrate => "integration",
        }
    }

    /// "Abort finishing feature/x?".
    pub(in crate::view) fn gerund(self) -> &'static str {
        match self {
            Self::Start => "starting",
            Self::Finish => "finishing",
            Self::Update => "updating",
            Self::Integrate => "integrating",
        }
    }
}

/// The branches a paused command moved and the tag it created.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct PutBack<'a> {
    pub(in crate::view) moved: &'a [String],
    pub(in crate::view) tag: Option<&'a str>,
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
        /// the push failed; `None` once an Abort stopped part-way, when only
        /// Abort may go on.
        resume: Option<GitFlowResume>,
        /// Another tool's, which records nothing to put back.
        foreign: bool,
        /// Another tool's is always a finish.
        command: PausedCommand,
        /// What Abort puts back, for this app's own command; `None` for
        /// another tool's, or once an Abort stopped part-way.
        put_back: Option<PutBack<'a>>,
    },
    Unreadable(&'a str),
}

pub(in crate::view) fn git_flow_pause(repo: &RepoState) -> Option<GitFlowPause<'_>> {
    let Loadable::Ready(snapshot) = &repo.git_flow else {
        return None;
    };
    let paused = match &snapshot.paused {
        Some(PausedOperation::Own {
            command,
            pause,
            moved,
            tag,
        }) => GitFlowPause::Paused {
            branch: Some(command.branch()),
            target: None,
            resume: Some(if *pause == Some(FlowPause::Push) {
                GitFlowResume::RetryPush
            } else {
                GitFlowResume::Continue
            }),
            foreign: false,
            command: PausedCommand::of(command),
            put_back: Some(PutBack {
                moved,
                tag: tag.as_deref(),
            }),
        },
        Some(PausedOperation::Aborting { command }) => GitFlowPause::Paused {
            branch: Some(command.branch()),
            target: None,
            resume: None,
            foreign: false,
            command: PausedCommand::of(command),
            put_back: None,
        },
        Some(PausedOperation::GitFlowNext(state)) => GitFlowPause::Paused {
            branch: Some(&state.full_branch_name),
            target: Some(&state.parent_branch),
            resume: Some(GitFlowResume::Continue),
            foreign: true,
            command: PausedCommand::Finish,
            put_back: None,
        },
        Some(PausedOperation::Avh { target }) => GitFlowPause::Paused {
            branch: None,
            target: Some(target),
            resume: Some(GitFlowResume::Continue),
            foreign: true,
            command: PausedCommand::Finish,
            put_back: None,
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

/// The paused Git Flow command holds Git's operation in progress, so its
/// controls replace Git's.
pub(in crate::view) fn git_flow_holds_git_operation(repo: &RepoState) -> bool {
    matches!(&repo.git_flow, Loadable::Ready(snapshot) if snapshot.holds_git_operation())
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

pub(in crate::view::panels::popover) fn topic_target<'a>(
    repo: &'a RepoState,
    topic: &'a TopicType,
    branch: &str,
) -> &'a str {
    if topic.parent == topic.start_point
        && let Some(base) = repo
            .git_flow
            .ready()
            .and_then(|snapshot| snapshot.branch_bases.get(branch))
        && repo
            .branches
            .ready()
            .is_some_and(|locals| locals.iter().any(|local| local.name == *base))
    {
        return base;
    }
    &topic.parent
}

/// The checked-out branch, when Git Flow finishes it.
pub(in crate::view) fn finishable_branch(repo: &RepoState) -> Option<&str> {
    let head = checked_out_branch(repo)?;
    finishable_topic(flow_config(repo)?, head).map(|_| head)
}

pub(in crate::view) fn updatable_topic<'a>(
    config: &'a FlowConfig,
    branch: &'a str,
) -> Option<&'a TopicType> {
    match classify(branch, config) {
        FlowRole::Topic { topic, .. } if !topic.parent.is_empty() => Some(topic),
        _ => None,
    }
}

pub(in crate::view) fn updatable_branch(repo: &RepoState) -> Option<&str> {
    let head = checked_out_branch(repo)?;
    updatable_topic(flow_config(repo)?, head).map(|_| head)
}

pub(in crate::view) fn update_unavailable(repo: &RepoState) -> Option<&'static str> {
    if flow_config(repo).is_none() {
        Some(NOT_SET_UP)
    } else if git_flow_paused(repo) {
        Some(COMMAND_PAUSED)
    } else if updatable_branch(repo).is_none() {
        Some("Check out a topic branch that has a parent first.")
    } else {
        None
    }
}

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

/// The checked-out branch, when it is a base branch Git Flow integrates
/// into a parent.
pub(in crate::view) fn integrable_branch(repo: &RepoState) -> Option<&str> {
    let head = checked_out_branch(repo)?;
    integrate_parent(flow_config(repo)?, head).map(|_| head)
}

/// Why Integrate Into Parent is off; `None` when it can run.
pub(in crate::view) fn integrate_unavailable(repo: &RepoState) -> Option<&'static str> {
    if flow_config(repo).is_none() {
        Some(NOT_SET_UP)
    } else if git_flow_paused(repo) {
        Some(COMMAND_PAUSED)
    } else if integrable_branch(repo).is_none() {
        Some(NOT_INTEGRABLE)
    } else {
        None
    }
}

/// Why Continue or Retry push is off; `None` when a readable Git Flow command
/// is paused, no Abort of it stopped part-way and, for Continue, no conflict
/// is left. The bar, the next-action menu and the palette all go by it.
pub(in crate::view) fn continue_unavailable(repo: &RepoState) -> Option<&'static str> {
    match git_flow_pause(repo) {
        None => Some(NOTHING_PAUSED),
        Some(GitFlowPause::Unreadable(_)) => Some(RECORD_UNREADABLE),
        Some(GitFlowPause::Paused { resume: None, .. }) => Some(ABORT_UNFINISHED),
        Some(GitFlowPause::Paused {
            resume: Some(GitFlowResume::Continue),
            ..
        }) if repo.has_unstaged_conflicts => Some(CONFLICTS_LEFT),
        Some(GitFlowPause::Paused {
            resume: Some(_), ..
        }) => None,
    }
}

/// Why Abort is off; `None` while anything is paused, readable or not.
pub(in crate::view) fn abort_unavailable(repo: &RepoState) -> Option<&'static str> {
    (!git_flow_paused(repo)).then_some(NOTHING_PAUSED)
}

/// The last finish here while Undo can reverse it, or why it can't: the
/// snapshot keeps the finish, and the loaded branches show whether any
/// branch it moved has moved since.
pub(in crate::view) fn finish_undo(repo: &RepoState) -> Result<&FinishUndo, UndoWithheld> {
    let undo = match &repo.git_flow {
        Loadable::Ready(snapshot) => snapshot.undo.as_ref(),
        _ => None,
    };
    let undo = undo.ok_or(UndoWithheld::NoFinish)?;
    if undo.restoring {
        return Ok(undo);
    }
    let branches = repo.branches.ready().ok_or(UndoWithheld::NoFinish)?;
    undo.moved_since(|name| {
        branches
            .iter()
            .find(|branch| branch.name == name)
            .map(|branch| &branch.target)
    })?;
    Ok(undo)
}

/// Why Undo Finish is off; `None` when it can run.
pub(in crate::view) fn undo_unavailable(repo: &RepoState) -> Option<&'static str> {
    if git_flow_paused(repo) {
        return Some(COMMAND_PAUSED);
    }
    finish_undo(repo).err().map(|withheld| withheld.reason())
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
