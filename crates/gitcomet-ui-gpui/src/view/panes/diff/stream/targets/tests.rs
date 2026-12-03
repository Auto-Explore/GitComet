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
        keys(stream_entries(&repo, &scope, split, None)),
        [PathBuf::from("a.rs"), PathBuf::from("c.rs")],
        "split view keeps untracked files in their own section"
    );
    assert_eq!(
        keys(stream_entries(
            &repo,
            &scope,
            split,
            Some(Arc::from([2, 0]))
        )),
        [PathBuf::from("c.rs"), PathBuf::from("a.rs")],
        "the details pane's order wins over source order"
    );

    let combined = stream_list(&repo, &scope, &selected, ChangeTrackingView::Combined).unwrap();
    assert_eq!(stream_entries(&repo, &scope, combined, None).len(), 3);
    let entries = stream_entries(&repo, &scope, combined, None);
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
    let entries = stream_entries(&repo, &scope, list, Some(Arc::from([1, 0])));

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
        stream_body(FileStatusKind::Conflicted, Some(&stats(2))),
        StreamBody::Conflict
    );
    assert_eq!(
        stream_body(
            FileStatusKind::Modified,
            Some(&stats(STREAM_DEFERRED_CHANGED_LINES + 1))
        ),
        StreamBody::Deferred
    );
    assert_eq!(
        stream_body(
            FileStatusKind::Modified,
            Some(&stats(STREAM_DEFERRED_CHANGED_LINES))
        ),
        StreamBody::Diff
    );
    // Unknown counts (a binary, stats not loaded) load as usual.
    assert_eq!(
        stream_body(FileStatusKind::Modified, None),
        StreamBody::Diff
    );
}
