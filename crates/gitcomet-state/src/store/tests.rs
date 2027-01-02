use super::*;
use crate::model::{CloneOpStatus, CloneProgressStage, DiagnosticKind, Loadable, RepoState};
use crate::msg::StatusEffect;
use crate::msg::{Effect, RepoActionKind, RepoCommandKind};
use gitcomet_core::branch_cleanup::{BranchCleanupChoice, BranchCleanupTarget};
use gitcomet_core::domain::{
    Branch, Commit, CommitDetails, CommitId, DiffArea, DiffTarget, LogCursor, LogPage, LogScope,
    ReflogEntry, Remote, RemoteBranch, RepoSpec, RepoStatus, StashEntry,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{
    CancellationToken, CommandOutput, MergeFastForward, PullMode, Result,
};
use gitcomet_core::test_support::{UnconfiguredRepository, git_tool::run_git};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[track_caller]
pub(super) fn wait_for_store(
    store: &AppStore,
    events: &smol::channel::Receiver<StoreEvent>,
    ready: impl Fn(&AppState) -> bool,
) {
    let completed = smol::block_on(smol::future::or(
        async {
            while !ready(&store.snapshot()) {
                events.recv().await.unwrap();
            }
            true
        },
        async {
            // Keep the 30-second store wait for multi-step Git operations
            // and allow the Windows I/O budget when it is longer.
            let timeout = Duration::from_secs(30).max(gitcomet_core::test_support::IO_TIMEOUT);
            smol::Timer::after(timeout).await;
            false
        },
    ));
    assert!(
        completed,
        "store condition timed out: {:?}",
        store.snapshot()
    );
}

/// A clean-up of these branches, chosen from a list read just now.
pub(in crate::store) fn chosen_branches(targets: &[BranchCleanupTarget]) -> BranchCleanupChoice {
    BranchCleanupChoice {
        listed_at: SystemTime::now(),
        targets: targets.to_vec(),
    }
}

fn stash_entry(index: usize) -> StashEntry {
    StashEntry {
        index,
        id: CommitId(format!("stash-{index}").into()),
        message: "saved work".into(),
        created_at: None,
    }
}

fn stash_target(index: usize) -> crate::model::StashTarget {
    crate::model::StashTarget::at(&[stash_entry(index)], index).unwrap()
}

fn fill_set_active_repo_inline(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    unchanged: bool,
    effects: &mut reducer::SetActiveRepoEffects,
) {
    let inputs = reducer::test_inputs::for_message(state, repos, Msg::SetActiveRepo { repo_id });
    reducer::fill_set_active_repo_inline(&inputs, state, repo_id, unchanged, effects);
}

/// The empty workspace snapshot the history-switch tests seed nav histories
/// with: no diff target, no preview/edit mode, no selection besides the
/// commit. Kept beside the other store fixtures so tests do not re-write the
/// same struct literal.
pub(in crate::store) fn snapshot_with_commit(
    selected_commit: Option<CommitId>,
) -> crate::model::MainViewSnapshot {
    crate::model::MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    }
}

/// A repository that only knows its own workdir. The store keeps a backend per
/// repo id and reads `spec()` off it; these tests drive the reducer directly and
/// never call through to Git.
pub(in crate::store) type DummyRepo = UnconfiguredRepository;

pub(in crate::store) struct FailingBackend;

impl GitBackend for FailingBackend {
    fn open(&self, _path: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        Err(Error::new(ErrorKind::Unsupported(
            "store test backend open failure",
        )))
    }
}

fn wait_for_state_changed(event_rx: &smol::channel::Receiver<StoreEvent>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match event_rx.try_recv() {
            Ok(StoreEvent::StateChanged) => return,
            Err(smol::channel::TryRecvError::Empty) => {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for StoreEvent::StateChanged"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(smol::channel::TryRecvError::Closed) => {
                panic!("store event channel closed unexpectedly")
            }
        }
    }
}

fn has_worktree_status_effect(effects: &[Effect], repo_id: RepoId) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Status(StatusEffect::LoadWorktreeStatus { repo_id: candidate }) if *candidate == repo_id
        )
    })
}

fn has_staged_status_effect(effects: &[Effect], repo_id: RepoId) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Status(StatusEffect::LoadStagedStatus { repo_id: candidate }) if *candidate == repo_id
        )
    })
}

fn has_combined_status_effect(effects: &[Effect], repo_id: RepoId) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Status(StatusEffect::LoadStatus { repo_id: candidate }) if *candidate == repo_id
        )
    })
}

fn has_status_refresh_effects(effects: &[Effect], repo_id: RepoId) -> bool {
    has_combined_status_effect(effects, repo_id)
        || (has_worktree_status_effect(effects, repo_id)
            && has_staged_status_effect(effects, repo_id))
}

#[test]
fn app_store_clone_dispatches_restore_and_close_paths() {
    let backend: Arc<dyn GitBackend> = Arc::new(FailingBackend);
    let (store, event_rx) = AppStore::new_test(backend);
    let cloned = store.clone();

    cloned.dispatch(Msg::RestoreSession {
        open_repos: Vec::new(),
        active_repo: None,
    });
    wait_for_state_changed(&event_rx);

    store.dispatch(Msg::CloseRepo {
        repo_id: RepoId(999),
    });
    wait_for_state_changed(&event_rx);

    let snapshot = store.snapshot();
    assert!(snapshot.repos.is_empty());
    assert_eq!(snapshot.active_repo, None);
}

#[test]
fn app_store_dispatch_converts_its_argument_into_a_message() {
    let backend: Arc<dyn GitBackend> = Arc::new(FailingBackend);
    let (store, event_rx) = AppStore::new_test(backend);

    store.dispatch(crate::msg::InternalMsg::SessionPersistFailed {
        repo_id: None,
        action: "testing dispatch",
        error: "disk full".to_string(),
    });
    wait_for_state_changed(&event_rx);

    let snapshot = store.snapshot();
    assert!(
        snapshot
            .notifications
            .iter()
            .any(|notification| notification.message.contains("testing dispatch")),
        "{:?}",
        snapshot.notifications
    );
}

#[test]
fn app_store_open_repo_effect_propagates_open_error_into_state() {
    let backend: Arc<dyn GitBackend> = Arc::new(FailingBackend);
    let (store, event_rx) = AppStore::new_test(backend);

    let base_guard = tempfile::tempdir().expect("create tempdir");
    let base = base_guard.path().to_path_buf();
    let expected_workdir = canonicalize_or_original(base.clone());

    store.dispatch(Msg::OpenRepo(base));

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let snapshot = store.snapshot();
        if let Some(repo) = snapshot.repos.first()
            && matches!(repo.open, Loadable::Error(_))
        {
            assert_eq!(repo.spec.workdir, expected_workdir);
            assert_eq!(snapshot.active_repo, Some(repo.id));
            let error = repo.feedback.last_error.as_deref().unwrap_or_default();
            assert!(
                error.contains("store test backend open failure"),
                "unexpected open error: {error}"
            );
            return;
        }

        assert!(
            Instant::now() < deadline,
            "timed out waiting for repo open error in store state"
        );
        let _ = event_rx.try_recv();
        std::thread::sleep(Duration::from_millis(10));
    }
}

mod actions_emit_effects;
mod auth_prompt;
mod bare_mode;
mod commit_authors;
mod commit_signatures;
mod conflict_session;
mod conflict_telemetry;
mod diff_selection;
mod diff_sessions;
mod effects;
mod external_and_history;
mod file_browser_follow;
mod filesystem;
mod filesystem_engine;
mod git_flow;
mod git_flow_finish;
mod git_flow_shared;
mod git_flow_start;
mod history_hidden_refs;
mod linked_commit;
mod maintenance;
mod prepared_inputs;
mod reducer_diagnostics;
mod repo_management;
mod repo_monitor;
mod repository_preferences;
mod send_failures;
mod worktree_redirect;
mod worktree_scanning;

pub(in crate::store) use worktree_redirect::repo_with_linked_worktree;
