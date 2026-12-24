//! What is hidden under the name of a deleted branch or a removed remote is
//! forgotten, so that a new one of that name starts out shown. Only what the
//! replaced listing held counts as gone: another window may have added and
//! hidden something this load predates, and a Reload or a failed load starts
//! the comparison over.

use crate::model::{HiddenFromHistory, Loadable, RepoState, RepositoryPreferenceUpdate};
use crate::msg::Effect;
use gitcomet_core::domain::{Branch, Remote, RemoteBranch};
use gitcomet_core::hidden_branches::{HiddenBranch, HiddenBranchKind};
use rustc_hash::FxHashSet;

pub(super) fn remotes_listed(repo: &RepoState, loaded: &[Remote]) -> Option<Effect> {
    let gone = gone(&repo.remotes, loaded, |remote| remote.name.as_str());
    let hidden = repo.hidden_from_history();
    let on_gone = |entry: &&HiddenBranch| {
        let remote = entry.remote.as_deref();
        remote.is_some_and(|remote| gone.contains(remote))
    };
    let remotes = hidden.remotes.iter();
    let entries = HiddenFromHistory {
        remotes: remotes
            .filter(|remote| gone.contains(remote.as_str()))
            .cloned()
            .collect(),
        branches: hidden.branches.iter().filter(on_gone).cloned().collect(),
    };
    show_again(repo, entries)
}

pub(super) fn branches_listed(repo: &RepoState, loaded: &[Branch]) -> Option<Effect> {
    if !has_branch_entries(repo, |remote| remote.is_none()) {
        return None;
    }
    let gone = gone(&repo.branches, loaded, |branch| branch.name.as_str());
    forget_branches(repo, |remote, name| remote.is_none() && gone.contains(name))
}

pub(super) fn remote_branches_listed(repo: &RepoState, loaded: &[RemoteBranch]) -> Option<Effect> {
    if !has_branch_entries(repo, |remote| remote.is_some()) {
        return None;
    }
    let gone = gone(&repo.remote_branches, loaded, |branch| {
        (branch.remote.as_str(), branch.name.as_str())
    });
    forget_branches(repo, |remote, name| {
        remote.is_some_and(|remote| gone.contains(&(remote, name)))
    })
}

fn has_branch_entries(repo: &RepoState, on: impl Fn(Option<&str>) -> bool) -> bool {
    let mut entries = repo.hidden_from_history().branches.iter();
    entries.any(|entry| entry.kind == HiddenBranchKind::Branch && on(entry.remote.as_deref()))
}

fn gone<'a, T, K: Eq + std::hash::Hash>(
    listed: &'a Loadable<std::sync::Arc<Vec<T>>>,
    loaded: &'a [T],
    key: impl Fn(&'a T) -> K,
) -> FxHashSet<K> {
    let listed = listed.ready().into_iter().flat_map(|list| list.iter());
    let mut gone: FxHashSet<K> = listed.map(&key).collect();
    for item in loaded {
        gone.remove(&key(item));
    }
    gone
}

fn forget_branches(
    repo: &RepoState,
    is_gone: impl Fn(Option<&str>, &str) -> bool,
) -> Option<Effect> {
    let entries = repo.hidden_from_history().branches.iter().filter(|entry| {
        entry.kind == HiddenBranchKind::Branch && is_gone(entry.remote.as_deref(), &entry.path)
    });
    let entries = HiddenFromHistory {
        branches: entries.cloned().collect(),
        ..Default::default()
    };
    show_again(repo, entries)
}

fn show_again(repo: &RepoState, entries: HiddenFromHistory) -> Option<Effect> {
    if entries.is_empty() {
        return None;
    }
    let update = RepositoryPreferenceUpdate::HistoryVisibility {
        entries,
        hidden: false,
    };
    super::repository_preferences::update_effect(repo, update)
}
