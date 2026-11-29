use super::*;
use gitcomet_core::domain::{FileStatus, FileStatusKind, RepoSpec, WorktreeDirtySummary};
use std::path::{Path, PathBuf};

const MAIN: &str = "/tmp/worktree-selection/main";
const LINKED: &str = "/tmp/worktree-selection/linked";

fn repo() -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from(MAIN),
        },
    );
    repo.worktree_status = Loadable::Ready(Arc::new(Vec::new()));
    repo.staged_status = Loadable::Ready(Arc::new(Vec::new()));
    repo.worktree_dirty = Loadable::Ready(Arc::new(Vec::new()));
    repo
}

fn head() -> CommitId {
    CommitId("a".into())
}

fn dirty_linked(repo: &mut RepoState) {
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: PathBuf::from(LINKED),
        head: Some(head()),
        modified: 1,
        ..Default::default()
    }]));
}

#[test]
fn a_clean_worktree_is_selected_through_its_head_commit() {
    let mut repo = repo();
    let path = Path::new(LINKED);
    assert!(!worktree_row_selected(&repo, path, Some(&head())));
    repo.history_state.selected_commit = Some(head());
    assert!(worktree_row_selected(&repo, path, Some(&head())));
}

#[test]
fn a_dirty_linked_worktree_is_selected_through_its_changes_row_only() {
    let mut repo = repo();
    dirty_linked(&mut repo);
    let path = Path::new(LINKED);
    repo.history_state.selected_commit = Some(head());
    assert!(!worktree_row_selected(&repo, path, Some(&head())));
    repo.history_state.selected_commit = None;
    repo.history_state.worktree_selection = Some(PathBuf::from(LINKED));
    assert!(worktree_row_selected(&repo, path, Some(&head())));
}

#[test]
fn the_dirty_main_worktree_is_selected_through_the_working_tree_row() {
    let mut repo = repo();
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: PathBuf::from("file.txt"),
        kind: FileStatusKind::Modified,
        conflict: None,
    }]));
    let path = Path::new(MAIN);
    assert!(worktree_row_selected(&repo, path, Some(&head())));
    repo.history_state.selected_commit = Some(head());
    assert!(!worktree_row_selected(&repo, path, Some(&head())));
    repo.history_state.selected_commit = None;
    repo.history_state.worktree_selection = Some(PathBuf::from(LINKED));
    assert!(!worktree_row_selected(&repo, path, Some(&head())));
}
