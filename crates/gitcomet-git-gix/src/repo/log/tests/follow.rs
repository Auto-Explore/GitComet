use super::{init_test_repo, open_repo};
use crate::repo::log::LogFileFollowCacheKey;
use gitcomet_core::domain::{Commit, CommitId, HistorySubject};
use std::sync::Arc;

fn key(i: usize) -> LogFileFollowCacheKey {
    LogFileFollowCacheKey {
        head_oid: None,
        subject: HistorySubject::File(format!("tracked-{i}.txt").into()),
        shallow: None,
    }
}

fn commits(count: usize, subject_len: usize) -> Arc<Vec<Commit>> {
    Arc::new(vec![
        Commit {
            id: CommitId("1".repeat(40).into()),
            parent_ids: Default::default(),
            summary: "x".repeat(subject_len).into(),
            author: "author".into(),
            time: std::time::UNIX_EPOCH,
        };
        count
    ])
}

#[test]
fn follow_cache_limits_rows_across_files_and_keeps_most_recent() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let repo = open_repo(dir.path());
    for i in 0..20 {
        repo.store_log_file_follow_commits(key(i), commits(6_000, 10), &Default::default())
            .unwrap();
    }
    let entries = repo.history_cache.file_follow.lock().unwrap();
    assert!(entries.iter().map(|e| e.commits.len()).sum::<usize>() <= 50_000);
    assert_eq!(entries.last().unwrap().key, key(19));
}

#[test]
fn follow_cache_counts_heap_text_and_rejects_oversize_without_eviction() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let repo = open_repo(dir.path());
    for i in 0..16 {
        repo.store_log_file_follow_commits(key(i), commits(1_000, 2_000), &Default::default())
            .unwrap();
    }
    let before = {
        let entries = repo.history_cache.file_follow.lock().unwrap();
        let text: usize = entries
            .iter()
            .flat_map(|e| e.commits.iter())
            .map(|c| c.summary.len())
            .sum();
        assert!(text <= 16 * 1024 * 1024);
        assert_eq!(entries.last().unwrap().key, key(15));
        entries.len()
    };
    repo.store_log_file_follow_commits(key(20), commits(501, 40_000), &Default::default())
        .unwrap();
    repo.store_log_file_follow_commits(key(21), commits(50_001, 0), &Default::default())
        .unwrap();
    let entries = repo.history_cache.file_follow.lock().unwrap();
    assert_eq!(entries.len(), before);
    assert_eq!(entries.last().unwrap().key, key(15));
}

#[test]
fn a_folder_is_not_answered_from_a_file_of_its_path() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let repo = open_repo(dir.path());
    let file = key(1);
    repo.store_log_file_follow_commits(file.clone(), commits(1, 10), &Default::default())
        .unwrap();
    let folder = LogFileFollowCacheKey {
        subject: HistorySubject::Folder(file.subject.path().to_path_buf()),
        ..file.clone()
    };
    assert!(repo.cached_log_file_follow_commits(&folder).is_none());
    assert!(repo.cached_log_file_follow_commits(&file).is_some());
}

#[test]
fn an_oversized_continuation_returns_every_commit_without_displacing_a_warm_walk() {
    use super::{commit_file, git_stdout, git_success, git_with_stdin, write_file};
    use gitcomet_core::services::GitRepository as _;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let path = "old.txt";
    write_file(root, path, "before");
    git_success(root, &["add", path]);
    let bytes = crate::repo::log::cache::LOG_FILE_FOLLOW_CACHE_BYTES + 1;
    git_with_stdin(root, &["commit", "-q", "-F", "-"], &vec![b'x'; bytes]);
    git_success(root, &["mv", path, "new.txt"]);
    git_success(root, &["commit", "-qm", "rename"]);
    commit_file(root, "new.txt", "a", "after");
    commit_file(root, "new.txt", "b", "latest");
    let repo = open_repo(root);
    let warm = commits(2, 20);
    repo.store_log_file_follow_commits(key(99), warm.clone(), &Default::default())
        .unwrap();

    let path = std::path::Path::new("new.txt");
    let head = repo.log_file_page(path, 2, None).unwrap();
    let cursor = head.next_cursor.as_ref().expect("two more rows");
    let tail = repo.log_file_page(path, 2, Some(cursor)).unwrap();
    assert_eq!(tail.commits.len(), 2);
    assert_eq!(tail.commits[1].summary.len(), bytes);
    assert!(tail.next_cursor.is_none());
    let expected = git_stdout(root, &["log", "--follow", "--format=%H", "--", "new.txt"]);
    let ids = head
        .commits
        .iter()
        .chain(&tail.commits)
        .map(|c| &*c.id.0)
        .collect::<Vec<_>>();
    assert_eq!(ids, expected.lines().collect::<Vec<_>>());

    let entries = repo.history_cache.file_follow.lock().unwrap();
    assert_eq!(entries.len(), 1);
    assert!(Arc::ptr_eq(&entries[0].commits, &warm));
}
