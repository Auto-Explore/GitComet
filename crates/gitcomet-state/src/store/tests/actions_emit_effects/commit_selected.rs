//! A commit of ticked changes travels as an ordinary commit; only its result
//! can carry a note about the staging area.

use super::*;
use crate::model::CommitRequest;
use gitcomet_core::services::{CommitOperationOutcome, GitHooks};
use gitcomet_core::stash::{CommitSelection, StashSnapshot};
use std::collections::BTreeMap;

fn opened_state(repo_id: RepoId) -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state
}

fn request(selection: Option<Arc<CommitSelection>>) -> CommitRequest {
    CommitRequest {
        message: "picked".into(),
        amend: false,
        push_after_commit: false,
        hooks: GitHooks::Run,
        selection,
    }
}

fn selection() -> Arc<CommitSelection> {
    Arc::new(CommitSelection {
        snapshot: Arc::new(StashSnapshot {
            head: gitcomet_core::domain::CommitId("1111".into()),
            files: BTreeMap::new(),
        }),
        selected: BTreeMap::new(),
    })
}

#[test]
fn a_commit_with_or_without_a_selection_schedules_the_same_commit_effect() {
    for selection in [None, Some(selection())] {
        let repo_id = RepoId(1);
        let mut state = opened_state(repo_id);
        let effects = reduce(
            &mut RepositoryRuntimes::default(),
            &AtomicU64::new(1),
            &mut state,
            Msg::Commit {
                repo_id,
                request: request(selection.clone()),
            },
        );
        match effects.as_slice() {
            [
                Effect::Commit {
                    repo_id: RepoId(1),
                    request: sent,
                    identity: None,
                    auth: None,
                    shelve: None,
                },
            ] => assert_eq!(sent, &request(selection.clone())),
            other => panic!("{other:?}"),
        }
        assert_eq!(state.repos[0].commit_in_flight, 1);
        assert_eq!(
            state.repos[0].pending.commit_retry,
            Some(request(selection))
        );
    }
}

#[test]
fn a_commit_whose_staging_area_was_not_updated_still_completes_and_says_so() {
    let repo_id = RepoId(1);
    let mut state = opened_state(repo_id);
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Commit {
            repo_id,
            request: request(Some(selection())),
        },
    );
    let note = "Commit created. The staging area could not be updated. Refresh.";
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CommitFinished {
            repo_id,
            request: request(Some(selection())),
            shelve: None,
            result: Ok(CommitOperationOutcome {
                local_branch: Some("main".into()),
                pre_head: None,
                post_head: Some(gitcomet_core::domain::CommitId("2222".into())),
                staging_note: Some(note.into()),
            }),
        }),
    );
    let repo = &state.repos[0];
    assert_eq!(repo.commit_in_flight, 0);
    assert_eq!(repo.pending.commit_retry, None);
    let messages: Vec<_> = repo
        .feedback
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(messages, [note]);
    assert!(
        repo.feedback
            .command_log
            .iter()
            .any(|entry| entry.command == "Commit" && entry.ok),
        "the commit itself completed"
    );
}
