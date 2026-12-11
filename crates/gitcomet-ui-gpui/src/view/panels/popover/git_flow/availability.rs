//! When Git Flow's setup and settings are offered, shared by the menu and the
//! command palette so the two agree.

use gitcomet_core::git_flow::config::FlowConfig;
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
