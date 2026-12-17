use super::{init_test_repo, open_repo};
use crate::repo::log::LogFileFollowCacheKey;
use gitcomet_core::domain::{Commit, CommitId};
use std::sync::Arc;

fn key(i: usize) -> LogFileFollowCacheKey {
    LogFileFollowCacheKey {
        head_oid: None,
        path: format!("tracked-{i}.txt").into(),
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
