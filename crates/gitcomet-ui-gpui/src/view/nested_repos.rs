//! Offers to open the Git repositories found inside the active repository's
//! working folder. Nothing on disk changes: chosen repositories open as tabs.

use super::toast_host::NestedReposToast;
use super::{GitCometView, GitCometViewMode, PopoverKind, repository_names};
use gitcomet_state::model::{Loadable, RepoId};
use gitcomet_state::msg::Msg;
use gpui::{SharedString, Window};
use std::path::PathBuf;
use std::sync::Arc;

/// Shown when the scan hit its folder limit.
pub(in crate::view) const NESTED_SCAN_TRUNCATED: &str =
    "Scan stopped after 4,000 folders. Some repositories may be missing.";

/// The repositories a scan found, for the checklist that opens them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct NestedReposChoice {
    pub(in crate::view) repo_id: RepoId,
    pub(in crate::view) parent_name: SharedString,
    pub(in crate::view) repos: Vec<NestedRepoRow>,
    pub(in crate::view) truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct NestedRepoRow {
    pub(in crate::view) path: PathBuf,
    pub(in crate::view) relative_path: SharedString,
}

/// The repositories in `scan` that are not already open in this window.
pub(in crate::view) fn unopened_repos(
    scan: &gitcomet_core::nested_repos::NestedScan,
    open: &[&std::path::Path],
) -> Vec<NestedRepoRow> {
    scan.repos
        .iter()
        .filter(|repo| {
            !open.iter().any(|path| {
                gitcomet_core::nested_repos::same_path(
                    &gitcomet_core::path_utils::canonicalize_or_original(path.to_path_buf()),
                    &repo.root,
                )
            })
        })
        .map(|repo| NestedRepoRow {
            path: repo.root.clone(),
            relative_path: repo.relative_path.clone().into(),
        })
        .collect()
}

impl GitCometView {
    /// The active repository's latest scan result the user has not answered.
    fn pending_nested_repos(&self) -> Option<(NestedReposChoice, u64, bool)> {
        if self.view_mode != GitCometViewMode::Normal {
            return None;
        }
        let repo = self.active_repo()?;
        let Loadable::Ready(scan) = &repo.nested_repos else {
            return None;
        };
        if self.nested_repos_answered.get(&repo.id) == Some(&repo.nested_repos_rev) {
            return None;
        }
        let open: Vec<&std::path::Path> = self
            .state
            .repos
            .iter()
            .map(|repo| repo.spec.workdir.as_path())
            .collect();
        let repos = unopened_repos(scan, &open);
        if repos.is_empty() && !repo.nested_repos_manual {
            return None;
        }
        Some((
            NestedReposChoice {
                repo_id: repo.id,
                parent_name: repository_names::display_name(repo),
                repos,
                truncated: scan.truncated,
            },
            repo.nested_repos_rev,
            repo.nested_repos_manual,
        ))
    }

    /// The notice for the active repository's unanswered scan, if any.
    pub(super) fn nested_repos_toast(&self) -> Option<NestedReposToast> {
        let (choice, revision, manual) = self.pending_nested_repos()?;
        Some(NestedReposToast {
            repo_id: choice.repo_id,
            revision,
            parent_name: choice.parent_name,
            count: choice.repos.len(),
            truncated: choice.truncated,
            offer_never: !manual,
        })
    }

    pub(super) fn answer_nested_repos(&mut self, repo_id: RepoId, revision: u64) {
        self.nested_repos_answered.insert(repo_id, revision);
    }

    /// "Don't ask again for this repository": stops the scan after opening.
    pub(super) fn never_offer_nested_repos(&mut self, repo_id: RepoId, revision: u64) {
        self.answer_nested_repos(repo_id, revision);
        self.store.dispatch(Msg::UpdateRepositoryPreference {
            repo_id,
            update: gitcomet_state::model::RepositoryPreferenceUpdate::NestedScanDismissed(true),
        });
    }

    /// Opens the checklist of the repositories the notice offered.
    pub(super) fn choose_nested_repos(
        &mut self,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((choice, revision, _)) = self.pending_nested_repos() else {
            return;
        };
        if choice.repo_id != repo_id {
            return;
        }
        self.answer_nested_repos(repo_id, revision);
        self.open_popover_centered(PopoverKind::NestedReposChoice(Arc::new(choice)), window, cx);
        cx.notify();
    }

    /// Opens each of `paths` as a tab and keeps `parent` active.
    pub(super) fn open_nested_repos(
        &mut self,
        parent: RepoId,
        paths: Vec<PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        for path in paths {
            self.activate_or_open_repo_path(path, cx);
        }
        if self.state.repos.iter().any(|repo| repo.id == parent) {
            self.store.dispatch(Msg::SetActiveRepo { repo_id: parent });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::nested_repos::{NestedRepo, NestedScan};

    #[test]
    fn repositories_already_open_are_not_offered() {
        let temp = tempfile::tempdir().unwrap();
        let open = temp.path().join("open");
        let closed = temp.path().join("closed");
        std::fs::create_dir_all(&open).unwrap();
        std::fs::create_dir_all(&closed).unwrap();
        let canonical = |path: &std::path::Path| {
            gitcomet_core::path_utils::canonicalize_or_original(path.to_path_buf())
        };
        let scan = NestedScan {
            repos: vec![
                NestedRepo {
                    root: canonical(&closed),
                    relative_path: "closed".into(),
                },
                NestedRepo {
                    root: canonical(&open),
                    relative_path: "open".into(),
                },
            ],
            truncated: false,
        };
        let rows = unopened_repos(&scan, &[open.as_path()]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path.as_ref(), "closed");
    }
}
