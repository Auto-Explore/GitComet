//! The branches and branch folders a user hid from the history graph.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenBranchKind {
    /// The branch of exactly this name.
    Branch,
    /// Every branch below `path/`, now and later.
    Folder,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct HiddenBranch {
    /// `None` for a local branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Without the remote and without a trailing `/`.
    pub path: String,
    pub kind: HiddenBranchKind,
}

impl HiddenBranch {
    pub fn branch(remote: Option<&str>, name: &str) -> Self {
        Self::new(remote, name, HiddenBranchKind::Branch)
    }

    pub fn folder(remote: Option<&str>, path: &str) -> Self {
        Self::new(remote, path, HiddenBranchKind::Folder)
    }

    fn new(remote: Option<&str>, path: &str, kind: HiddenBranchKind) -> Self {
        Self {
            remote: remote.map(ToOwned::to_owned),
            path: path.to_owned(),
            kind,
        }
    }

    /// `wip`, `origin/wip`, `dependabot/`, `origin/dependabot/`.
    pub fn label(&self) -> String {
        let remote = self.remote.iter().flat_map(|remote| [remote.as_str(), "/"]);
        let end = match self.kind {
            HiddenBranchKind::Branch => "",
            HiddenBranchKind::Folder => "/",
        };
        remote.chain([self.path.as_str(), end]).collect()
    }
}

/// Sorted and without duplicates, so equal sets are equal values, and cheap to
/// clone: history walks and view caches are keyed on it.
#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(from = "Vec<HiddenBranch>", into = "Vec<HiddenBranch>")]
pub struct HiddenBranches(Arc<[HiddenBranch]>);

impl HiddenBranches {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &HiddenBranch> {
        self.0.iter()
    }

    /// The outermost hidden folder that the branch or folder at `path` is in.
    pub fn folder_above(&self, remote: Option<&str>, path: &str) -> Option<&HiddenBranch> {
        path.match_indices('/')
            .find_map(|(at, _)| self.find(remote, &path[..at], HiddenBranchKind::Folder))
    }

    /// The entry that hides the branch `name`: a folder it is in, before the
    /// branch itself.
    pub fn covering(&self, remote: Option<&str>, name: &str) -> Option<&HiddenBranch> {
        if self.is_empty() {
            return None;
        }
        self.folder_above(remote, name)
            .or_else(|| self.find(remote, name, HiddenBranchKind::Branch))
    }

    /// This set with every one of `entries` hidden, or with every one shown.
    pub fn with(&self, entries: &Self, hidden: bool) -> Self {
        let kept = self
            .iter()
            .filter(|entry| hidden || entries.0.binary_search(entry).is_err());
        let added = entries.iter().filter(|_| hidden);
        kept.chain(added).cloned().collect()
    }

    /// The entry for exactly this branch or folder.
    pub fn find(
        &self,
        remote: Option<&str>,
        path: &str,
        kind: HiddenBranchKind,
    ) -> Option<&HiddenBranch> {
        let wanted = (remote, path, kind);
        let entry_key = |entry: &HiddenBranch| {
            (entry.remote.as_deref(), entry.path.as_str(), entry.kind).cmp(&wanted)
        };
        self.0
            .binary_search_by(entry_key)
            .ok()
            .map(|ix| &self.0[ix])
    }
}

impl FromIterator<HiddenBranch> for HiddenBranches {
    fn from_iter<I: IntoIterator<Item = HiddenBranch>>(entries: I) -> Self {
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_unstable();
        entries.dedup();
        Self(entries.into())
    }
}

impl From<Vec<HiddenBranch>> for HiddenBranches {
    fn from(entries: Vec<HiddenBranch>) -> Self {
        entries.into_iter().collect()
    }
}

impl From<HiddenBranches> for Vec<HiddenBranch> {
    fn from(set: HiddenBranches) -> Self {
        set.0.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covering(set: &HiddenBranches, remote: Option<&str>, name: &str) -> Option<String> {
        set.covering(remote, name).map(HiddenBranch::label)
    }

    #[test]
    fn a_branch_covers_its_name_and_a_folder_what_is_below_it() {
        let set = HiddenBranches::from_iter([
            HiddenBranch::folder(None, "feature"),
            HiddenBranch::branch(None, "wip"),
            HiddenBranch::branch(None, "feature/a/b"),
            HiddenBranch::folder(None, "feature/a"),
            HiddenBranch::branch(None, "wip"),
        ]);
        assert_eq!(set.len(), 4);
        for (name, by) in [
            ("wip", Some("wip")),
            ("wip/x", None),
            ("wip2", None),
            ("feature", None),
            ("features/x", None),
            ("feature/x", Some("feature/")),
            ("feature/a/b", Some("feature/")),
        ] {
            assert_eq!(covering(&set, None, name).as_deref(), by, "{name}");
            assert_eq!(covering(&set, Some("origin"), name), None, "{name}");
        }
        let above = |path| set.folder_above(None, path).map(HiddenBranch::label);
        assert_eq!(above("feature"), None);
        assert_eq!(above("feature/a").as_deref(), Some("feature/"));
    }

    #[test]
    fn a_remote_with_a_slash_is_not_a_folder_of_another() {
        let set = HiddenBranches::from_iter([HiddenBranch::folder(Some("team"), "x")]);
        assert_eq!(
            covering(&set, Some("team"), "x/a").as_deref(),
            Some("team/x/")
        );
        assert_eq!(covering(&set, Some("team/x"), "a"), None);
    }

    #[test]
    fn entries_are_added_and_taken_out_as_a_group() {
        let [a, b, c] = ["a", "b", "c"].map(|name| HiddenBranch::branch(None, name));
        let set = HiddenBranches::from_iter([b.clone(), a.clone()]);
        let change = HiddenBranches::from_iter([c.clone(), b.clone()]);
        assert_eq!(
            set.with(&change, true),
            [a.clone(), b, c].into_iter().collect()
        );
        assert_eq!(set.with(&change, false), [a].into_iter().collect());
    }

    #[test]
    fn a_saved_set_is_sorted_when_read() {
        let json = r#"[{"path":"b","kind":"branch"},{"remote":"origin","path":"a","kind":"folder"},{"path":"b","kind":"branch"}]"#;
        let set: HiddenBranches = serde_json::from_str(json).unwrap();
        let expected = [
            HiddenBranch::folder(Some("origin"), "a"),
            HiddenBranch::branch(None, "b"),
        ];
        assert_eq!(set, expected.into_iter().collect());
        let again = serde_json::to_string(&set).unwrap();
        assert_eq!(serde_json::from_str::<HiddenBranches>(&again).unwrap(), set);
    }
}
