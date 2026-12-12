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

/// One config value. `key` is `gitflow.<subsection>.<name>` with the section
/// and name lower-cased, as Git compares them; the subsection keeps its case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigEntry {
    pub key: String,
    /// `None` for a key written without `=`, which Git reads as boolean true.
    pub value: Option<String>,
}

impl ConfigEntry {
    pub fn new(key: impl Into<String>, value: Option<&str>) -> Self {
        Self {
            key: key.into(),
            value: value.map(str::to_owned),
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

    /// `gitflow.worktree.<branch>.managed` is true: Git Flow made the
    /// branch's worktree.
    pub fn worktree_managed(&self, branch: &str) -> bool {
        self.value(&FlowKey::worktree(branch, MANAGED))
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
}

/// The committed `.gitflow` file at the repository root.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum SharedFlowFile {
    #[default]
    Absent,
    /// Its `gitflow.*` values in file order.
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
