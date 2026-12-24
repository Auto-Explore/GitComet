use crate::model::{AppState, Loadable, RepoState};
use crate::msg::Effect;
use crate::msg::StatusEffect;
use crate::store::reducer::prepared::ReducerInputs;
use gitcomet_core::domain::{DiffArea, DiffTarget, FileSource, FileStatusKind};
use gitcomet_core::filesystem::{JournalMove, OperationId, OperationResult, PathChange};
use gitcomet_core::path_utils::git_relative_path;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) fn selected_target_after_changes(
    repo: &RepoState,
    changes: &[PathChange],
) -> Option<DiffTarget> {
    selected_file_after_changes(repo, changes).0
}

fn selected_file_after_changes(
    repo: &RepoState,
    changes: &[PathChange],
) -> (Option<DiffTarget>, bool) {
    let Some(mut target) = repo.diff_state.diff_target.clone() else {
        return (None, false);
    };
    let mut kind = repo.selected_unstaged_kind();
    for change in changes {
        if !retarget_diff(
            &mut target,
            repo.diff_state.content_preview,
            &mut kind,
            |path| live_file_after_change(&repo.spec.workdir, change, path),
        ) {
            return (Some(target), true);
        }
    }
    (Some(target), false)
}

fn path_after_change(root: &Path, change: &PathChange, path: &Path) -> Option<PathBuf> {
    let absolute = root.join(path);
    if change
        .old
        .as_ref()
        .is_some_and(|old| absolute.starts_with(old))
    {
        return change
            .retarget(&absolute)
            .and_then(|next| next.strip_prefix(root).ok().map(git_relative_path));
    }
    Some(path.to_path_buf())
}

fn live_file_after_change(root: &Path, change: &PathChange, path: &Path) -> Option<PathBuf> {
    if let (Some(old), Some(new)) = (&change.old, &change.new) {
        let absolute = root.join(path);
        if absolute.starts_with(new) && !absolute.starts_with(old) {
            return None;
        }
    }
    path_after_change(root, change, path)
}

fn retarget_diff(
    target: &mut DiffTarget,
    content: bool,
    kind: &mut Option<FileStatusKind>,
    retarget: impl FnOnce(&Path) -> Option<PathBuf>,
) -> bool {
    let DiffTarget::WorkingTree {
        path,
        area: DiffArea::Unstaged,
        worktree: None,
        ..
    } = target
    else {
        return true;
    };
    if !content && *kind == Some(FileStatusKind::Deleted) {
        return true;
    }
    let Some(next) = retarget(path) else {
        if content
            || matches!(
                kind,
                Some(FileStatusKind::Added | FileStatusKind::Untracked)
            )
        {
            return false;
        }
        *kind = Some(FileStatusKind::Deleted);
        return true;
    };
    *path = next;
    true
}

pub(super) fn finished(
    inputs: &ReducerInputs,
    state: &mut AppState,
    result: OperationResult,
) -> Vec<Effect> {
    let filesystem = &mut state.filesystem;
    filesystem.pending.remove(&result.id);
    if filesystem
        .progress
        .as_ref()
        .is_some_and(|progress| progress.id == result.id)
    {
        filesystem.progress = None;
    }
    filesystem.undo_available = result.undo_available;
    filesystem.redo_available = result.redo_available;
    let effects = if result.changes.is_empty() || filesystem.path_changes_applied(result.id) {
        Vec::new()
    } else {
        // Document saves are acknowledged by their presenter without a path broadcast.
        if result.saved_version.is_none() {
            filesystem.awaiting_path_broadcast.insert(result.id);
        }
        apply_paths(inputs, state, &result.changes, result.journal)
    };
    state.filesystem.completed.push_back(result);
    effects
}

pub(super) fn paths_changed(
    inputs: &ReducerInputs,
    state: &mut AppState,
    operation: OperationId,
    changes: &[PathChange],
    journal: Option<JournalMove>,
) -> Vec<Effect> {
    if changes.is_empty() {
        return Vec::new();
    }
    let filesystem = &mut state.filesystem;
    let local = filesystem.awaiting_path_broadcast.remove(&operation);
    if filesystem.last_path_broadcast.replace(operation) == Some(operation) || local {
        return Vec::new();
    }
    apply_paths(inputs, state, changes, journal)
}

/// Brings back the visits `journal` retired whose files `changes` return. It runs after
/// every change: a later one, such as a merged folder's child moving back into its
/// restored folder, would read a revived visit as replaced.
fn revive_restored_visits(repo: &mut RepoState, changes: &[PathChange], journal: JournalMove) {
    let root = &repo.spec.workdir;
    let restores = |path: &Path| {
        let path = root.join(path);
        changes
            .iter()
            .filter_map(|change| change.new.as_ref())
            .any(|new| path.starts_with(new))
    };
    repo.navigation.view_history.revive(journal, |entry| {
        entry.source == FileSource::WorkingDirectory && restores(&entry.path)
    });
    repo.navigation.main_history.revive(journal, |entry| {
        entry.live_content_path().is_some_and(restores)
    });
}

fn apply_paths(
    inputs: &ReducerInputs,
    state: &mut AppState,
    changes: &[PathChange],
    journal: Option<JournalMove>,
) -> Vec<Effect> {
    let restored_by = journal.map(JournalMove::inverse);
    let mut effects = vec![];
    for repo in &mut state.repos {
        let root = &repo.spec.workdir;
        if !changes.iter().any(|change| {
            change
                .old
                .iter()
                .chain(change.new.iter())
                .any(|p| p.starts_with(root) || root.starts_with(p))
        }) {
            continue;
        }
        let (diff_target, removed) = selected_file_after_changes(repo, changes);
        if removed && repo.diff_state.edit_mode {
            repo.navigation.removed_live_editor = true;
        }
        for change in changes {
            let retarget = |path: &Path| path_after_change(root, change, path);
            repo.file_browser.selection.paths = repo
                .file_browser
                .selection
                .paths
                .iter()
                .filter_map(|p| retarget(p))
                .collect();
            repo.file_browser.selection.focused = repo
                .file_browser
                .selection
                .focused
                .as_deref()
                .and_then(retarget);
            repo.file_browser.selection.anchor = repo
                .file_browser
                .selection
                .anchor
                .as_deref()
                .and_then(retarget);
            repo.file_browser.expanded_dirs = repo
                .file_browser
                .expanded_dirs
                .iter()
                .filter_map(|p| retarget(p).map(Arc::new))
                .collect();
            for paths in [
                &mut repo.file_browser.revealed_paths,
                &mut repo.file_browser.pending_recursive_expansions,
            ] {
                *paths = paths.iter().filter_map(|p| retarget(p)).collect();
            }
            let retarget_live = |path: &Path| live_file_after_change(root, change, path);
            if repo.file_browser.source == FileSource::WorkingDirectory
                && let Some(pending) = &mut repo.file_browser.pending_reopen
            {
                if let Some(path) = retarget_live(&pending.path) {
                    pending.path = path;
                } else {
                    repo.file_browser.pending_reopen = None;
                }
            }
            repo.navigation
                .view_history
                .update_live_entries(restored_by, |entry| {
                    if entry.source != FileSource::WorkingDirectory {
                        return true;
                    }
                    let Some(next) = retarget_live(&entry.path) else {
                        return false;
                    };
                    entry.path = next;
                    true
                });
            if let Some(view) = &mut repo.diff_state.edit_return_view {
                let mut kind = repo
                    .navigation
                    .main_history
                    .entries()
                    .rev()
                    .find(|entry| entry.diff_target.as_ref() == Some(&view.target))
                    .and_then(|entry| entry.unstaged_kind);
                if !retarget_diff(
                    &mut view.target,
                    view.content_preview,
                    &mut kind,
                    retarget_live,
                ) {
                    repo.diff_state.edit_return_view = None;
                }
            }
            repo.navigation
                .main_history
                .update_live_entries(restored_by, |entry| {
                    entry.diff_target.as_mut().is_none_or(|target| {
                        retarget_diff(
                            target,
                            entry.content_preview || entry.edit_mode,
                            &mut entry.unstaged_kind,
                            retarget_live,
                        )
                    })
                });
        }
        if let Some(journal) = journal {
            revive_restored_visits(repo, changes, journal);
        }
        repo.file_browser.stale = true;
        repo.file_browser.bump_rev();
        if diff_target != repo.diff_state.diff_target {
            repo.set_diff_target(diff_target.clone());
            if let Some(target) = diff_target {
                let plan = super::util::selected_diff_load_plan(inputs, repo, &target);
                super::util::apply_selected_diff_load_plan_state(repo, plan);
                repo.diff_state.inline_submodule_diff = None;
                repo.bump_diff_state_rev();
                effects.extend(super::util::diff_reload_effects(
                    inputs, repo, repo.id, target,
                ));
            }
        }
        if !matches!(repo.file_browser.entries, Loadable::NotLoaded) {
            effects.push(Effect::LoadFileBrowser {
                repo_id: repo.id,
                source: repo.file_browser.source.clone(),
            });
        }
        effects.push(Effect::Status(StatusEffect::LoadStatus {
            repo_id: repo.id,
        }));
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RepoId, RepoState};
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_core::filesystem::{Filesystem, Operation, Request};

    fn paths_changed(state: &mut AppState, changes: &[PathChange]) {
        let operation = OperationId::allocate();
        let inputs = crate::store::reducer::test_inputs::for_message(
            state,
            &Default::default(),
            crate::msg::Msg::FilesystemPathsChanged {
                operation,
                changes: changes.to_vec(),
                journal: None,
            },
        );
        super::paths_changed(&inputs, state, operation, changes, None);
    }

    fn selected_repo(root: &Path) -> AppState {
        let mut state = AppState::test_default();
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: root.into(),
            },
        );
        repo.file_browser.selection.paths = ["folder", "folder/nested/file", "keep.txt"]
            .map(PathBuf::from)
            .into();
        repo.file_browser.selection.focused = Some("folder/nested/file".into());
        repo.file_browser.selection.anchor = Some("folder".into());
        repo.file_browser.expanded_dirs = ["folder", "folder/nested", "unrelated"]
            .into_iter()
            .map(|path| Arc::new(PathBuf::from(path)))
            .collect();
        repo.file_browser.revealed_paths = ["folder/nested/file", "keep.txt"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        repo.file_browser.pending_recursive_expansions = ["folder", "unrelated"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        state.repos.push(repo);
        state
    }

    /// `PathBuf` equality ignores the separator, and Git in a WSL
    /// distribution reads `\` as part of a file name.
    #[test]
    fn a_retargeted_path_keeps_the_separators_git_uses() {
        let root = Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" });
        let change = PathChange {
            old: Some(root.join("folder")),
            new: Some(root.join("renamed")),
        };
        let path = path_after_change(root, &change, Path::new("folder/nested/file")).unwrap();
        assert_eq!(path.as_os_str(), "renamed/nested/file");
    }

    #[test]
    fn filesystem_moves_retarget_only_live_views_in_history_and_editor_returns() {
        use crate::model::ViewHistoryEntry;
        use gitcomet_core::domain::CommitId;
        let old = PathBuf::from("folder/nested/file");
        let live = DiffTarget::working_tree(old.clone(), DiffArea::Unstaged);
        let targets = [
            live.clone(),
            DiffTarget::working_tree(old.clone(), DiffArea::Staged),
            DiffTarget::commit(CommitId("abc".into()), old.clone()),
            DiffTarget::commit_range(
                CommitId("abc".into()),
                Some(CommitId("def".into())),
                Some(old.clone()),
            ),
        ];
        for original in &targets {
            for edit in [false, true] {
                for parent in [false, true] {
                    let directory = tempfile::tempdir().unwrap();
                    let root = directory.path();
                    let new = PathBuf::from(if parent {
                        "renamed/nested/file"
                    } else {
                        "folder/nested/new"
                    });
                    let new_live = DiffTarget::working_tree(new.clone(), DiffArea::Unstaged);
                    let mut state = selected_repo(root);
                    let repo = &mut state.repos[0];
                    repo.diff_state.content_preview = original == &live;
                    for target in &targets {
                        repo.diff_state.diff_target = Some(target.clone());
                        repo.navigation
                            .main_history
                            .record(repo.main_view_snapshot());
                    }
                    for source in [
                        FileSource::WorkingDirectory,
                        FileSource::Commit(CommitId("abc".into())),
                    ] {
                        repo.navigation.view_history.record(ViewHistoryEntry {
                            source,
                            path: old.clone(),
                            old_path: None,
                        });
                    }
                    repo.diff_state.diff_target = Some(original.clone());
                    let repos = Default::default();
                    if edit {
                        super::super::diff_selection::open_file_editor(
                            &crate::store::reducer::test_inputs::for_message(
                                &state,
                                &repos,
                                crate::msg::Msg::OpenFileEditor {
                                    repo_id: RepoId(1),
                                    path: old.clone(),
                                },
                            ),
                            &mut state,
                            RepoId(1),
                            old.clone(),
                        );
                    }
                    paths_changed(
                        &mut state,
                        &[PathChange {
                            old: Some(root.join(if parent { Path::new("folder") } else { &old })),
                            new: Some(root.join(if parent { Path::new("renamed") } else { &new })),
                        }],
                    );
                    let repo = &state.repos[0];
                    let viewed: Vec<_> = repo.navigation.view_history.entries().collect();
                    assert_eq!(viewed[0].path, new);
                    assert_eq!(viewed[1].path, old);
                    for (entry, target) in repo.navigation.main_history.entries().zip(&targets) {
                        assert_eq!(
                            entry.diff_target.as_ref(),
                            Some(if target == &live { &new_live } else { target })
                        );
                    }
                    if edit {
                        assert_eq!(repo.diff_state.diff_target, Some(new_live.clone()));
                        super::super::diff_selection::exit_diff_edit_mode(
                            &crate::store::reducer::test_inputs::for_message(
                                &state,
                                &repos,
                                crate::msg::Msg::ExitDiffEditMode { repo_id: RepoId(1) },
                            ),
                            &mut state,
                            RepoId(1),
                        );
                    }
                    let repo = &state.repos[0];
                    assert_eq!(
                        repo.diff_state.diff_target.as_ref(),
                        Some(if original == &live {
                            &new_live
                        } else {
                            original
                        })
                    );
                    assert_eq!(repo.diff_state.content_preview, original == &live);
                    assert!(!repo.diff_state.edit_mode);
                }
            }
        }
    }

    #[test]
    fn filesystem_move_mappings_match_repository_paths_and_retarget_selections() {
        let directory = tempfile::tempdir().unwrap();
        let root =
            gitcomet_core::path_utils::canonicalize_or_original(directory.path().to_path_buf());
        std::fs::create_dir_all(root.join("folder/nested")).unwrap();
        std::fs::write(root.join("folder/nested/file"), b"contents").unwrap();
        let mut state = selected_repo(&root);
        let result = Filesystem::default().execute(
            Request::new(Operation::Rename {
                // On Windows, this input has a verbatim prefix and RepoSpec does not.
                source: std::fs::canonicalize(root.join("folder")).unwrap(),
                name: "renamed".into(),
            }),
            |_| {},
        );
        assert!(result.succeeded(), "{:?}", result.items);
        paths_changed(&mut state, &result.changes);
        let selection = &state.repos[0].file_browser.selection;
        assert_eq!(
            selection.paths,
            ["renamed", "renamed/nested/file", "keep.txt"]
                .map(PathBuf::from)
                .into()
        );
        assert_eq!(
            selection.focused.as_deref(),
            Some(Path::new("renamed/nested/file"))
        );
        assert_eq!(selection.anchor.as_deref(), Some(Path::new("renamed")));
    }

    #[test]
    fn removing_a_parent_clears_selection_before_the_next_toggle_and_operation() {
        for move_out in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join("repo");
            std::fs::create_dir_all(root.join("folder/nested")).unwrap();
            for path in ["folder/nested/file", "keep.txt", "next.txt"] {
                std::fs::write(root.join(path), b"contents").unwrap();
            }
            let mut state = selected_repo(&root);
            let new = move_out.then(|| directory.path().join("moved"));
            if let Some(new) = &new {
                std::fs::rename(root.join("folder"), new).unwrap();
            } else {
                std::fs::remove_dir_all(root.join("folder")).unwrap();
            }
            paths_changed(
                &mut state,
                &[PathChange {
                    old: Some(root.join("folder")),
                    new,
                }],
            );
            let browser = &mut state.repos[0].file_browser;
            assert_eq!(browser.selection.paths, [PathBuf::from("keep.txt")].into());
            assert!(browser.selection.focused.is_none());
            assert!(browser.selection.anchor.is_none());
            assert_eq!(
                browser.revealed_paths,
                [PathBuf::from("keep.txt")].into_iter().collect()
            );
            assert_eq!(
                browser.pending_recursive_expansions,
                [PathBuf::from("unrelated")].into_iter().collect()
            );
            assert_eq!(
                browser.expanded_dirs,
                [Arc::new(PathBuf::from("unrelated"))].into_iter().collect()
            );
            browser
                .selection
                .click("next.txt".into(), &[], true, false, false);
            let result = Filesystem::default().execute(
                Request::new(Operation::Duplicate {
                    sources: browser
                        .selection
                        .paths
                        .iter()
                        .map(|path| root.join(path))
                        .collect(),
                }),
                |_| {},
            );
            assert!(result.succeeded(), "{:?}", result.items);
            assert_eq!(result.items.len(), 2);
        }
    }

    #[test]
    fn renames_retarget_selection_focus_anchor_and_expansion_within_the_repository() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut state = selected_repo(root);
        paths_changed(
            &mut state,
            &[PathChange {
                old: Some(root.join("folder")),
                new: Some(root.join("renamed")),
            }],
        );
        let browser = &state.repos[0].file_browser;
        assert_eq!(
            browser.revealed_paths,
            ["renamed/nested/file", "keep.txt"]
                .into_iter()
                .map(PathBuf::from)
                .collect()
        );
        assert_eq!(
            browser.pending_recursive_expansions,
            ["renamed", "unrelated"]
                .into_iter()
                .map(PathBuf::from)
                .collect()
        );
        assert_eq!(
            browser.selection.paths,
            ["renamed", "renamed/nested/file", "keep.txt"]
                .map(PathBuf::from)
                .into()
        );
        assert_eq!(
            browser.selection.focused.as_deref(),
            Some(Path::new("renamed/nested/file"))
        );
        assert_eq!(
            browser.selection.anchor.as_deref(),
            Some(Path::new("renamed"))
        );
        assert_eq!(
            browser.expanded_dirs,
            ["renamed", "renamed/nested", "unrelated"]
                .into_iter()
                .map(|p| Arc::new(PathBuf::from(p)))
                .collect()
        );
    }
}
