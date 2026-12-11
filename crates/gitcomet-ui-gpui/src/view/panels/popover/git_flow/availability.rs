//! When Git Flow's setup and settings are offered, shared by the menu and the
//! command palette so the two agree.

use crate::view::GitFlowPopoverKind;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::next_action::{FlowAction, next_actions};
use gitcomet_state::model::{Loadable, RepoState};

pub(in crate::view) const NO_COMMITS: &str = "Make the first commit, then set up Git Flow.";
pub(in crate::view) const NOT_SET_UP: &str = "Set up Git Flow first.";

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

/// A record of a paused finish exists in this worktree.
pub(in crate::view) fn finish_paused(repo: &RepoState) -> bool {
    let Loadable::Ready(snapshot) = &repo.git_flow else {
        return false;
    };
    let files = snapshot.state_files;
    files.own_operation || files.next_merge || files.avh_merge_base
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
    let actions = next_actions(config, checked_out_branch(repo), finish_paused(repo));
    let topic = actions
        .recommended
        .iter()
        .find_map(start_type)
        .and_then(|type_id| config.topics.iter().find(|topic| topic.id == type_id))
        .or(config.topics.first())?;
    Some(GitFlowPopoverKind::start(topic, String::new()))
}
