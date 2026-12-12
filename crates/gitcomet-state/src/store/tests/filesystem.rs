//! File operations through `reduce`.

use super::*;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::filesystem::{Operation, Request};
use std::sync::atomic::AtomicU64;

#[test]
fn a_document_save_releases_all_receipts_without_a_window_broadcast() {
    let dir = tempfile::tempdir().unwrap();
    let request = Request::new(Operation::Save {
        path: dir.path().join("saved.txt"),
        worktree: None,
        contents: Arc::from(&b"written"[..]),
        expected: None,
        overwrite: true,
    });
    let id = request.id;
    let result = gitcomet_core::filesystem::Filesystem::default().execute(request, |_| {});
    assert!(result.saved_version.is_some());
    assert!(!result.changes.is_empty());
    let mut state = AppState::test_default();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::FilesystemFinished(result),
    );
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::AcknowledgeFilesystemResults(vec![id]),
    );
    assert!(state.filesystem.awaiting_path_broadcast.is_empty());
    assert_eq!(state.filesystem.last_path_broadcast, None);
}

#[test]
fn a_pending_operation_is_tracked_without_copying_its_request() {
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let contents: Arc<[u8]> = Arc::from(&b"saved"[..]);
    let request = Request::new(Operation::Save {
        path: PathBuf::from("/tmp/saved.txt"),
        worktree: None,
        contents: Arc::clone(&contents),
        expected: None,
        overwrite: true,
    });
    let id = request.id;

    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::FilesystemRequest(request),
    );

    assert!(matches!(&effects[..], [Effect::Filesystem(sent)] if sent.id == id));
    assert_eq!(state.filesystem.pending.len(), 1);
    // Every store dispatch deep-copies AppState, so a request kept in it
    // (with a transfer's whole source list) is copied once per message.
    assert_eq!(
        Arc::strong_count(&contents),
        2,
        "only this test and the effect hold the request"
    );
}
