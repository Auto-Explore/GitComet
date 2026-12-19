use super::*;
use gitcomet_core::domain::{
    CommitDetails, CommitFileChange, CommitId, DiffArea, FileStatus, FileStatusKind, RepoSpec,
    RepoStatus,
};
use gitcomet_state::model::{Loadable, RepoId};

fn file(path: &str, kind: FileStatusKind) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind,
        conflict: None,
        submodule: None,
    }
}

fn repo_with_unstaged(files: Vec<FileStatus>) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/stream".into(),
        },
    );
    repo.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(files),
        }
        .into(),
    );
    repo
}

fn keys(entries: Vec<StreamEntry>) -> Vec<PathBuf> {
    entries.into_iter().map(|entry| entry.key).collect()
}

/// The entries of a list that is loaded.
fn listed(
    repo: &RepoState,
    scope: &StreamScope,
    list: StreamList,
    order: Option<Arc<[usize]>>,
) -> Vec<StreamEntry> {
    stream_entries(repo, scope, list, order).expect("the list is loaded")
}

#[test]
fn a_worktree_stream_walks_its_status_section_in_drawn_order() {
    let repo = repo_with_unstaged(vec![
        file("a.rs", FileStatusKind::Modified),
        file("new.rs", FileStatusKind::Untracked),
        file("c.rs", FileStatusKind::Modified),
    ]);
    let scope = StreamScope::Worktree {
        area: DiffArea::Unstaged,
    };
    let selected = DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged);

    let split = stream_list(&repo, &scope, &selected, ChangeTrackingView::SplitUntracked)
        .expect("a.rs is listed");
    assert_eq!(split, StreamList::Status(StatusSection::Unstaged));
    assert_eq!(
        keys(listed(&repo, &scope, split, None)),
        [PathBuf::from("a.rs"), PathBuf::from("c.rs")],
        "split view keeps untracked files in their own section"
    );
    assert_eq!(
        keys(listed(&repo, &scope, split, Some(Arc::from([2, 0])))),
        [PathBuf::from("c.rs"), PathBuf::from("a.rs")],
        "the details pane's order wins over source order"
    );

    let combined = stream_list(&repo, &scope, &selected, ChangeTrackingView::Combined).unwrap();
    assert_eq!(listed(&repo, &scope, combined, None).len(), 3);
    let entries = listed(&repo, &scope, combined, None);
    assert_eq!(
        entries[1].target,
        DiffTarget::working_tree("new.rs".into(), DiffArea::Unstaged)
    );
}

#[test]
fn a_commit_stream_walks_the_commit_file_list() {
    let mut repo = repo_with_unstaged(Vec::new());
    let commit = CommitId("c0ffee".into());
    let change = |path: &str| CommitFileChange::new(PathBuf::from(path), FileStatusKind::Modified);
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit.clone(),
        message: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: vec![change("x.rs"), change("y.rs")],
    }));
    let scope = StreamScope::Commit {
        commit_id: commit.clone(),
    };
    let selected = DiffTarget::commit(commit.clone(), "y.rs".into());

    let list = stream_list(&repo, &scope, &selected, ChangeTrackingView::Combined).unwrap();
    let entries = listed(&repo, &scope, list, Some(Arc::from([1, 0])));

    assert_eq!(
        keys(entries.clone()),
        [PathBuf::from("y.rs"), PathBuf::from("x.rs")]
    );
    assert_eq!(entries[0].target, selected);
}

#[test]
fn a_conflict_and_a_very_long_diff_are_not_loaded_as_diffs() {
    let stats = |changed: u32| gitcomet_core::domain::LineStats {
        additions: Some(changed),
        deletions: Some(0),
        edit: None,
    };
    assert_eq!(
        stream_body(FileStatusKind::Conflicted, Some(&stats(2)), false),
        StreamBody::Conflict
    );
    assert_eq!(
        stream_body(
            FileStatusKind::Modified,
            Some(&stats(STREAM_DEFERRED_CHANGED_LINES + 1)),
            false
        ),
        StreamBody::Deferred
    );
    assert_eq!(
        stream_body(
            FileStatusKind::Modified,
            Some(&stats(STREAM_DEFERRED_CHANGED_LINES)),
            false
        ),
        StreamBody::Diff
    );
    // Unknown counts (a binary, stats not loaded) load as usual.
    assert_eq!(
        stream_body(FileStatusKind::Modified, None, false),
        StreamBody::Diff
    );
}

/// A submodule the store summarizes is a card, even when its diff is short:
/// a section's session loads no summary.
#[test]
fn a_submodule_is_a_card_and_a_comparisons_stays_a_diff() {
    assert_eq!(
        stream_body(FileStatusKind::Modified, None, true),
        StreamBody::Submodule
    );

    let commit = CommitId("c0ffee".into());
    let mut repo = repo_with_unstaged(Vec::new());
    let mut gitlink = CommitFileChange::new(PathBuf::from("vendor/lib"), FileStatusKind::Modified);
    gitlink.is_submodule = true;
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit.clone(),
        message: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: vec![gitlink],
    }));
    let scope = StreamScope::Commit { commit_id: commit };
    let entries = listed(&repo, &scope, StreamList::Files { range: false }, None);
    assert_eq!(entries[0].body, StreamBody::Submodule);
}

/// A commit's list that is not loaded is unavailable, not empty: the stream
/// keeps the files it had instead of showing "0 files".
#[test]
fn a_list_that_is_not_loaded_is_unavailable_not_empty() {
    let repo = repo_with_unstaged(Vec::new());
    let scope = StreamScope::Commit {
        commit_id: CommitId("c0ffee".into()),
    };
    assert_eq!(
        stream_entries(&repo, &scope, StreamList::Files { range: false }, None),
        None
    );
    let worktree = StreamScope::Worktree {
        area: DiffArea::Unstaged,
    };
    assert_eq!(
        stream_entries(
            &repo,
            &worktree,
            StreamList::Status(StatusSection::CombinedUnstaged),
            None
        ),
        Some(Vec::new()),
        "a loaded list with no files is empty"
    );
}

/// Without a selected file to place, a stream walks its scope's own list.
#[test]
fn a_stream_without_a_selected_file_walks_its_scopes_list() {
    let unstaged = StreamScope::Worktree {
        area: DiffArea::Unstaged,
    };
    assert_eq!(
        default_stream_list(&unstaged, ChangeTrackingView::Combined),
        StreamList::Status(StatusSection::CombinedUnstaged)
    );
    assert_eq!(
        default_stream_list(&unstaged, ChangeTrackingView::SplitUntracked),
        StreamList::Status(StatusSection::Unstaged)
    );
    assert_eq!(
        default_stream_list(
            &StreamScope::Worktree {
                area: DiffArea::Staged
            },
            ChangeTrackingView::SplitUntracked
        ),
        StreamList::Status(StatusSection::Staged)
    );
}

/// The list is rebuilt only when its inputs move, so an input the memo
/// missed would leave the stream showing a stale list. Each thing
/// `stream_entries` reads is changed in turn and must move the inputs.
#[test]
fn the_list_inputs_move_with_everything_the_entries_are_read_from() {
    let unstaged = StreamScope::Worktree {
        area: DiffArea::Unstaged,
    };
    let files = || vec![file("a.rs", FileStatusKind::Modified)];
    let repo = repo_with_unstaged(files());
    let read = |repo: &RepoState, scope: &StreamScope| ListInputs::read(repo, scope, None);
    let base = read(&repo, &unstaged);
    assert_eq!(
        base,
        read(&repo, &unstaged),
        "the same state reads the same"
    );

    // The status list is replaced, as a refresh does, with equal files.
    let mut relisted = repo.clone();
    relisted.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(files()),
        }
        .into(),
    );
    assert_ne!(base, read(&relisted, &unstaged), "the status list");

    let mut counted = repo.clone();
    counted.uncommitted_line_stats = Loadable::Ready(Arc::default());
    assert_ne!(base, read(&counted, &unstaged), "the line stats");

    let mut with_submodules = repo.clone();
    with_submodules.submodules = Loadable::Ready(Arc::default());
    assert_ne!(base, read(&with_submodules, &unstaged), "the submodules");

    // The gitlink set changes its members and keeps its size.
    let mut one_gitlink = repo.clone();
    one_gitlink.head_gitlink_paths.insert("vendor/a".into());
    let mut other_gitlink = repo.clone();
    other_gitlink.head_gitlink_paths.insert("vendor/b".into());
    assert_ne!(base, read(&one_gitlink, &unstaged), "a gitlink");
    assert_ne!(
        read(&one_gitlink, &unstaged),
        read(&other_gitlink, &unstaged),
        "another gitlink in its place"
    );

    assert_ne!(
        base,
        ListInputs::read(&repo, &unstaged, Some(Arc::from([0]))),
        "the drawn order"
    );

    // A commit's list: its details load, then are replaced.
    let commit = CommitId("c0ffee".into());
    let scope = StreamScope::Commit {
        commit_id: commit.clone(),
    };
    let details = || {
        Loadable::Ready(Arc::new(CommitDetails {
            id: commit.clone(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            authored_at_unix: 0,
            committed_at: String::new(),
            committed_at_unix: 0,
            parent_ids: Vec::new(),
            files: vec![CommitFileChange::new(
                PathBuf::from("x.rs"),
                FileStatusKind::Modified,
            )],
        }))
    };
    let unloaded = read(&repo, &scope);
    let mut loaded = repo.clone();
    loaded.history_state.commit_details = details();
    let mut reloaded = repo.clone();
    reloaded.history_state.commit_details = details();
    assert_ne!(unloaded, read(&loaded, &scope), "the commit's details");
    assert_ne!(
        read(&loaded, &scope),
        read(&reloaded, &scope),
        "the details, replaced"
    );
}
