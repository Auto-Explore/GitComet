//! The raw reads Git Flow settings and state are built from.

use crate::git_flow::config::parse_bool;
use crate::git_flow::settings::FlowKey;

/// The committed settings file at the repository root.
pub const SHARED_FILE_NAME: &str = ".gitflow";
/// The branch property Start records the base branch in.
pub(crate) const BASE: &str = "base";
/// The worktree property that says Git Flow made the branch's worktree.
pub(crate) const MANAGED: &str = "managed";
/// Git's boolean true: what Start writes to `managed`, and what Git reads
/// for a key written without `=`.
pub(crate) const GIT_TRUE: &str = "true";

/// The config file a value came from, as `git config --show-scope` names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigScope {
    System,
    Global,
    /// The repository's own `.git/config`, what `git config --local` reads.
    Local,
    Worktree,
    /// The environment or the command line.
    Command,
}

/// One config value. `key` is `gitflow.<subsection>.<name>` with the section
/// and name lower-cased, as Git compares them; the subsection keeps its case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigEntry {
    pub key: String,
    /// `None` for a key written without `=`, which Git reads as boolean true.
    pub value: Option<String>,
    pub scope: ConfigScope,
}

impl ConfigEntry {
    /// A value from the repository's own config.
    pub fn new(key: impl Into<String>, value: Option<&str>) -> Self {
        Self::scoped(key, value, ConfigScope::Local)
    }

    pub fn scoped(key: impl Into<String>, value: Option<&str>, scope: ConfigScope) -> Self {
        Self {
            key: key.into(),
            value: value.map(str::to_owned),
            scope,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GitFlowInputs {
    /// Every `gitflow.*` value of the effective config, lowest precedence first.
    pub config: Vec<ConfigEntry>,
    pub core_hooks_path: Option<String>,
    pub shared_file: SharedFlowFile,
    pub state_files: FlowStateFiles,
}

impl GitFlowInputs {
    /// `gitflow.branch.<branch>.base`, the branch it was started from.
    pub fn branch_base(&self, branch: &str) -> Option<String> {
        self.value(&FlowKey::branch(branch, BASE))
            .flatten()
            .map(str::to_owned)
    }

    /// `gitflow.worktree.<branch>.managed` is true in the repository's own
    /// config: Git Flow made the branch's worktree. A value in any other
    /// scope is no record of this repository's worktrees.
    pub fn worktree_managed(&self, branch: &str) -> bool {
        self.local_value(&FlowKey::worktree(branch, MANAGED))
            .and_then(parse_bool)
            == Some(true)
    }

    /// The key's effective value, the last one written; `Some(None)` for a
    /// key written without `=`.
    pub fn value(&self, key: &FlowKey) -> Option<Option<&str>> {
        let key = key.to_string();
        self.config
            .iter()
            .rev()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.as_deref())
    }

    /// The key's value in the repository's own config, the only one Git Flow
    /// writes.
    pub fn local_value(&self, key: &FlowKey) -> Option<Option<&str>> {
        let key = key.to_string();
        self.config
            .iter()
            .rev()
            .find(|entry| entry.scope == ConfigScope::Local && entry.key == key)
            .map(|entry| entry.value.as_deref())
    }
}

/// The committed `.gitflow` file at the repository root.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum SharedFlowFile {
    #[default]
    Absent,
    /// Its `gitflow.*` values in file order, in the local scope they are
    /// copied to.
    Present(Vec<ConfigEntry>),
    Unreadable(String),
}

/// Raw contents of the files that record a paused Git Flow operation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FlowStateFiles {
    /// GitComet's own record in the worktree's git directory.
    pub own_operation: Option<Vec<u8>>,
    /// git-flow-next's `gitflow/state/merge.json` in the worktree's git directory.
    pub next_merge: Option<Vec<u8>>,
    /// git-flow AVH's `.gitflow/MERGE_BASE` in the worktree's git directory.
    pub avh_merge_base: Option<Vec<u8>>,
}

/// A paused-finish state file another tool leaves in the worktree's git
/// directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForeignStateFile {
    /// git-flow-next's `gitflow/state/merge.json`.
    NextMerge,
    /// git-flow AVH's `.gitflow/MERGE_BASE`.
    AvhMergeBase,
}

impl ForeignStateFile {
    pub const ALL: [Self; 2] = [Self::NextMerge, Self::AvhMergeBase];
}

#[cfg(test)]
mod tests {
    use crate::git_flow::inputs::{ConfigEntry, ConfigScope, GitFlowInputs};

    const MANAGED_KEY: &str = "gitflow.worktree.feature/x.managed";

    fn inputs(config: Vec<ConfigEntry>) -> GitFlowInputs {
        GitFlowInputs {
            config,
            ..GitFlowInputs::default()
        }
    }

    #[test]
    fn test_worktree_managed_reads_only_the_repositorys_own_config() {
        let global = ConfigEntry::scoped(MANAGED_KEY, Some("true"), ConfigScope::Global);
        assert!(!inputs(vec![global.clone()]).worktree_managed("feature/x"));
        assert!(
            !inputs(vec![
                ConfigEntry::new(MANAGED_KEY, Some("false")),
                ConfigEntry::scoped(MANAGED_KEY, Some("true"), ConfigScope::Worktree),
            ])
            .worktree_managed("feature/x")
        );
        assert!(
            inputs(vec![global, ConfigEntry::new(MANAGED_KEY, None)]).worktree_managed("feature/x")
        );
    }
}
