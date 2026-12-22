//! What the user hid from a repository's history graph.

use super::RepoState;
use gitcomet_core::domain::{Branch, RemoteBranch};
use gitcomet_core::hidden_branches::{HiddenBranch, HiddenBranches};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct HiddenFromHistory {
    #[serde(rename = "history_hidden_remotes")]
    pub remotes: BTreeSet<String>,
    #[serde(rename = "history_hidden_branches")]
    pub branches: HiddenBranches,
}

/// The entry that hides a branch or folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HiddenBy<'a> {
    Remote(&'a str),
    Branches(&'a HiddenBranch),
}

impl<'a> HiddenBy<'a> {
    pub fn label(self) -> Cow<'a, str> {
        match self {
            Self::Remote(name) => name.into(),
            Self::Branches(entry) => entry.label().into(),
        }
    }
}

impl HiddenFromHistory {
    pub fn is_empty(&self) -> bool {
        self.remotes.is_empty() && self.branches.is_empty()
    }

    pub fn len(&self) -> usize {
        self.remotes.len() + self.branches.len()
    }

    /// The hidden remote or folder that the branch or folder at `path` is in.
    pub fn above(&self, remote: Option<&str>, path: &str) -> Option<HiddenBy<'_>> {
        self.remote_of(remote).or_else(|| {
            self.branches
                .folder_above(remote, path)
                .map(HiddenBy::Branches)
        })
    }

    /// The entry that hides the branch `name`, the outermost one first.
    pub fn covering(&self, remote: Option<&str>, name: &str) -> Option<HiddenBy<'_>> {
        self.remote_of(remote)
            .or_else(|| self.branches.covering(remote, name).map(HiddenBy::Branches))
    }

    pub(crate) fn set(&mut self, entries: &Self, hidden: bool) {
        if hidden {
            self.remotes.extend(entries.remotes.iter().cloned());
        } else {
            self.remotes
                .retain(|remote| !entries.remotes.contains(remote));
        }
        self.branches = self.branches.with(&entries.branches, hidden);
    }

    fn remote_of(&self, remote: Option<&str>) -> Option<HiddenBy<'_>> {
        self.remotes
            .get(remote?)
            .map(|name| HiddenBy::Remote(name.as_str()))
    }
}

impl From<HiddenBranch> for HiddenFromHistory {
    fn from(entry: HiddenBranch) -> Self {
        Self {
            branches: [entry].into_iter().collect(),
            ..Self::default()
        }
    }
}

impl RepoState {
    pub fn hidden_from_history(&self) -> &HiddenFromHistory {
        static NONE: std::sync::LazyLock<HiddenFromHistory> =
            std::sync::LazyLock::new(HiddenFromHistory::default);
        self.shared_preferences
            .as_ref()
            .map_or(&NONE, |snapshot| &snapshot.preferences.hidden_from_history)
    }

    pub fn is_checked_out(&self, remote: Option<&str>, name: &str) -> bool {
        remote.is_none() && self.head_branch.ready().is_some_and(|head| head == name)
    }

    /// What hides a branch. Nothing hides the checked-out one, whose history
    /// every walk includes.
    pub fn branch_hidden_by(&self, remote: Option<&str>, name: &str) -> Option<HiddenBy<'_>> {
        self.hidden_from_history()
            .covering(remote, name)
            .filter(|_| !self.is_checked_out(remote, name))
    }

    fn history_shows(&self, remote: Option<&str>, name: &str) -> bool {
        self.branch_hidden_by(remote, name).is_none() || {
            let focus = &self.history_state.history_focus;
            match remote {
                Some(remote) => focus.covers_remote_branch(remote, name),
                None => focus.covers_local_branch(name),
            }
        }
    }

    /// The local branches the history graph names: the loaded ones, without
    /// the hidden ones the history is not focused on.
    pub fn history_branches_iter(&self) -> impl Iterator<Item = &Branch> {
        let branches = self
            .branches
            .ready()
            .into_iter()
            .flat_map(|list| list.iter());
        branches.filter(|branch| self.history_shows(None, &branch.name))
    }

    /// [`Self::history_branches_iter`] for the remote branches.
    pub fn history_remote_branches_iter(&self) -> impl Iterator<Item = &RemoteBranch> {
        let branches = self
            .remote_branches
            .ready()
            .into_iter()
            .flat_map(|list| list.iter());
        branches.filter(|branch| self.history_shows(Some(&branch.remote), &branch.name))
    }

    /// [`Self::history_branches_iter`] as an owned list, the loaded one while
    /// nothing is hidden.
    pub fn history_branches(&self) -> Arc<Vec<Branch>> {
        match self.branches.ready() {
            Some(loaded) if self.hidden_from_history().is_empty() => Arc::clone(loaded),
            _ => Arc::new(self.history_branches_iter().cloned().collect()),
        }
    }

    /// [`Self::history_branches`] for the remote branches.
    pub fn history_remote_branches(&self) -> Arc<Vec<RemoteBranch>> {
        match self.remote_branches.ready() {
            Some(loaded) if self.hidden_from_history().is_empty() => Arc::clone(loaded),
            _ => Arc::new(self.history_remote_branches_iter().cloned().collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_remote_is_named_before_what_is_hidden_in_it() {
        let hidden = HiddenFromHistory {
            remotes: ["origin".to_string()].into(),
            branches: [
                HiddenBranch::folder(Some("origin"), "bots"),
                HiddenBranch::folder(Some("fork"), "bots"),
                HiddenBranch::branch(None, "wip"),
            ]
            .into_iter()
            .collect(),
        };
        assert_eq!(hidden.len(), 4);
        let covering = |remote, name| hidden.covering(remote, name).map(HiddenBy::label);
        assert_eq!(
            covering(Some("origin"), "bots/a").as_deref(),
            Some("origin")
        );
        assert_eq!(
            covering(Some("fork"), "bots/a").as_deref(),
            Some("fork/bots/")
        );
        assert_eq!(covering(None, "wip").as_deref(), Some("wip"));
        assert_eq!(covering(None, "bots/a"), None);
        assert!(hidden.above(Some("fork"), "bots").is_none());
        assert!(hidden.above(Some("origin"), "bots").is_some());
        assert!(hidden.above(None, "wip").is_none());
    }
}
