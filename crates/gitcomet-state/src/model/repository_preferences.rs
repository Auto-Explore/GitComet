//! Preferences shared by all worktrees of one Git repository.

use gitcomet_core::domain::HistoryMode;
use gitcomet_core::issue_links::IssueLink;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RepositoryKey {
    CommonDir(PathBuf),
    Worktree(PathBuf),
}

impl RepositoryKey {
    pub(crate) fn for_repository(
        repo: &dyn gitcomet_core::services::GitRepository,
        workdir: &std::path::Path,
    ) -> Self {
        repo.common_dir()
            .map(gitcomet_core::path_utils::canonicalize_or_original)
            .map(Self::CommonDir)
            .unwrap_or_else(|| Self::Worktree(workdir.to_owned()))
    }

    pub fn storage_key(&self) -> String {
        let (prefix, path) = match self {
            Self::CommonDir(path) => ("common:", path),
            Self::Worktree(path) => ("worktree:", path),
        };
        format!("{prefix}{}", crate::session::path_storage_key(path))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryListKind {
    CommitFiles,
    RangeFiles,
    WorktreeFiles,
    CombinedUnstaged,
    Untracked,
    Unstaged,
    Staged,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryFileSort {
    #[default]
    PathAscending,
    PathDescending,
    FileTypeAscending,
    FileTypeDescending,
    EditSizeAscending,
    EditSizeDescending,
    Edits,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SharedRepositoryPreferences {
    #[serde(
        deserialize_with = "read_custom_name",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_name: Option<String>,
    #[serde(with = "history_mode_serde")]
    pub history_mode: HistoryMode,
    pub pinned_items: BTreeSet<String>,
    pub collapsed_items: BTreeSet<String>,
    pub file_sorts: BTreeMap<RepositoryListKind, RepositoryFileSort>,
    pub show_hidden_files: bool,
    pub show_ignored_files: bool,
    /// Remotes whose branches the history graph leaves out.
    pub history_hidden_remotes: BTreeSet<String>,
    /// The last "Also delete the remote branch" choice of a Git Flow finish,
    /// by branch type.
    pub flow_delete_remote: BTreeMap<String, bool>,
    /// The user's issue links in commit messages: the text before a number,
    /// and the address with `{id}` in the number's place.
    #[serde(deserialize_with = "read_issue_links")]
    pub issue_links: BTreeMap<String, String>,
}

impl Default for SharedRepositoryPreferences {
    fn default() -> Self {
        Self {
            custom_name: None,
            history_mode: HistoryMode::default(),
            pinned_items: BTreeSet::new(),
            collapsed_items: BTreeSet::new(),
            file_sorts: BTreeMap::new(),
            show_hidden_files: true,
            show_ignored_files: false,
            history_hidden_remotes: BTreeSet::new(),
            flow_delete_remote: BTreeMap::new(),
            issue_links: BTreeMap::new(),
        }
    }
}

/// Updates contain only the user's changes, never a stale window's whole map.
#[derive(Clone, Debug)]
pub enum RepositoryPreferenceUpdate {
    CustomName(Option<String>),
    HistoryMode(HistoryMode),
    Pin {
        key: String,
        pinned: bool,
    },
    RemovePins(BTreeSet<String>),
    CollapseItems {
        added: BTreeSet<String>,
        removed: BTreeSet<String>,
    },
    FileSort {
        list: RepositoryListKind,
        sort: RepositoryFileSort,
    },
    /// `None` leaves the other flag unchanged, including across stale menus.
    ExplorerVisibility {
        hidden: Option<bool>,
        ignored: Option<bool>,
    },
    RemoteHistoryVisibility {
        remote: String,
        hidden: bool,
    },
    FlowDeleteRemote {
        type_id: String,
        delete: bool,
    },
    /// `None` removes the link.
    IssueLink {
        prefix: String,
        address: Option<String>,
    },
}

impl RepositoryPreferenceUpdate {
    /// Whether the user saves this in Repository Settings, which waits for the
    /// write and shows its error, so nothing changes until it is on disk.
    pub(crate) fn is_explicit_save(&self) -> bool {
        matches!(self, Self::CustomName(_) | Self::IssueLink { .. })
    }
}

/// Drops an entry someone damaged and keeps the others.
fn read_issue_links<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let serde_json::Value::Object(entries) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(prefix, address)| {
            let address = address.as_str()?;
            IssueLink::parse(&prefix, address).ok()?;
            Some((prefix, address.to_owned()))
        })
        .collect())
}

fn read_custom_name<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_str().and_then(normalize_custom_name))
}

fn normalize_custom_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

impl SharedRepositoryPreferences {
    pub fn apply(&mut self, update: &RepositoryPreferenceUpdate) {
        match update {
            RepositoryPreferenceUpdate::CustomName(name) => {
                self.custom_name = name.as_deref().and_then(normalize_custom_name)
            }
            RepositoryPreferenceUpdate::HistoryMode(mode) => self.history_mode = *mode,
            RepositoryPreferenceUpdate::Pin { key, pinned } => {
                if *pinned {
                    self.pinned_items.insert(key.clone());
                } else {
                    self.pinned_items.remove(key);
                }
            }
            RepositoryPreferenceUpdate::RemovePins(keys) => {
                self.pinned_items.retain(|key| !keys.contains(key))
            }
            RepositoryPreferenceUpdate::CollapseItems { added, removed } => {
                self.collapsed_items.retain(|key| !removed.contains(key));
                self.collapsed_items.extend(added.iter().cloned());
            }
            RepositoryPreferenceUpdate::FileSort { list, sort } => {
                self.file_sorts.insert(*list, *sort);
            }
            RepositoryPreferenceUpdate::ExplorerVisibility { hidden, ignored } => {
                if let Some(hidden) = hidden {
                    self.show_hidden_files = *hidden;
                }
                if let Some(ignored) = ignored {
                    self.show_ignored_files = *ignored;
                }
            }
            RepositoryPreferenceUpdate::RemoteHistoryVisibility { remote, hidden } => {
                if *hidden {
                    self.history_hidden_remotes.insert(remote.clone());
                } else {
                    self.history_hidden_remotes.remove(remote);
                }
            }
            RepositoryPreferenceUpdate::FlowDeleteRemote { type_id, delete } => {
                self.flow_delete_remote.insert(type_id.clone(), *delete);
            }
            RepositoryPreferenceUpdate::IssueLink { prefix, address } => match address {
                Some(address) => {
                    self.issue_links.insert(prefix.clone(), address.clone());
                }
                None => {
                    self.issue_links.remove(prefix);
                }
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct RepositoryPreferencesSnapshot {
    pub key: RepositoryKey,
    pub revision: u64,
    pub preferences: Arc<SharedRepositoryPreferences>,
}

mod history_mode_serde {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        mode: &HistoryMode,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let name = match mode {
            HistoryMode::FullReachable => "full_reachable",
            HistoryMode::FirstParent => "first_parent",
            HistoryMode::NoMerges => "no_merges",
            HistoryMode::MergesOnly => "merges_only",
            HistoryMode::AllBranches => "all_branches",
        };
        serializer.serialize_str(name)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HistoryMode, D::Error> {
        let name = String::deserialize(deserializer)?;
        match name.as_str() {
            "full_reachable" => Ok(HistoryMode::FullReachable),
            "first_parent" => Ok(HistoryMode::FirstParent),
            "no_merges" => Ok(HistoryMode::NoMerges),
            "merges_only" => Ok(HistoryMode::MergesOnly),
            "all_branches" => Ok(HistoryMode::AllBranches),
            _ => Err(serde::de::Error::custom("unknown history mode")),
        }
    }
}
