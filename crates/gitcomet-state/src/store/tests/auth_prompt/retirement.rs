use super::{
    AppState, AtomicU64, AuthPromptKind, AuthPromptState, AuthRetryOperation, Msg, RepoCommandKind,
    RepoId, RepoSpec, RepoState, RepositoryRuntimes, auth_error, reduce, setup_open_repo,
};
use crate::model::{
    AuthPromptStatus, BranchExistsPromptOperation, BranchExistsPromptState,
    ForceDeleteBranchPrompt, ForceRemoveWorktreePrompt,
};
use crate::msg::InternalMsg;
use gitcomet_core::error::WorktreeRemovalBlocker;
use gitcomet_core::services::CancellationToken;

const CLOSED: RepoId = RepoId(1);
const LIVE: RepoId = RepoId(2);

fn setup() -> (RepositoryRuntimes, AppState) {
    let (repos, mut state) = setup_open_repo(CLOSED, "/closed");
    state.repos.insert(
        0,
        RepoState::new_opening(
            RepoId(3),
            RepoSpec {
                workdir: "/other".into(),
            },
        ),
    );
    state.repos.push(RepoState::new_opening(
        LIVE,
        RepoSpec {
            workdir: "/live".into(),
        },
    ));
    state.active_repo = Some(LIVE);
    (repos, state)
}

fn close_actions() -> [Msg; 3] {
    [
        Msg::CloseRepo { repo_id: CLOSED },
        Msg::CloseRepos {
            repo_ids: vec![RepoId(3), CLOSED, CLOSED, RepoId(4)],
            activate_after: Some(LIVE),
        },
        Msg::MoveRepoOut { repo_id: CLOSED },
    ]
}

fn challenge(repo_id: RepoId) -> Msg {
    Msg::Internal(InternalMsg::RepoCommandFinished {
        repo_id,
        command: RepoCommandKind::Push,
        result: Err(auth_error(
            "git push failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
        )),
    })
}

#[test]
fn closing_releases_owned_prompts_and_validation() {
    let _lock = super::super::staged_auth_test_lock();
    for close in close_actions() {
        let (mut repos, mut state) = setup();
        let ids = AtomicU64::new(4);
        reduce(&mut repos, &ids, &mut state, challenge(CLOSED));
        state.auth_prompt.as_mut().unwrap().status = AuthPromptStatus::Validating;
        let validation = CancellationToken::new();
        state.auth_validation_cancellation = Some(validation.clone());
        state.force_delete_branch_prompts = vec![
            ForceDeleteBranchPrompt {
                generation: 1,
                repo_id: CLOSED,
                name: "work".into(),
            },
            ForceDeleteBranchPrompt {
                generation: 2,
                repo_id: LIVE,
                name: "work".into(),
            },
        ];
        let live_removal = ForceRemoveWorktreePrompt {
            generation: 2,
            repo_id: LIVE,
            path: "/checkout".into(),
            delete_branch: None,
            blocker: WorktreeRemovalBlocker::Changes,
        };
        state.force_remove_worktree_prompts = vec![
            ForceRemoveWorktreePrompt {
                generation: 1,
                repo_id: CLOSED,
                ..live_removal.clone()
            },
            live_removal.clone(),
        ];
        state.branch_exists_prompt = Some(BranchExistsPromptState {
            repo_id: CLOSED,
            name: "work".into(),
            target: "HEAD".into(),
            operation: BranchExistsPromptOperation::CreateBranch,
        });
        let authors = |id| {
            state
                .repos
                .iter()
                .find(|repo| repo.id == id)
                .unwrap()
                .history_state
                .authors
                .cancellation
                .clone()
        };
        let departed = authors(CLOSED);
        let survivor = authors(LIVE);
        reduce(&mut repos, &ids, &mut state, close);
        assert!(departed.is_cancelled());
        assert!(!survivor.is_cancelled());
        assert!(state.auth_prompt.is_none());
        assert!(validation.is_cancelled());
        assert!(state.branch_exists_prompt.is_none());
        // Only the closed repository's offers go.
        assert_eq!(state.force_delete_branch_prompts.len(), 1);
        assert_eq!(state.force_delete_branch_prompts[0].repo_id, LIVE);
        assert_eq!(state.force_remove_worktree_prompts, [live_removal]);
        assert_eq!(state.active_repo, Some(LIVE));
        reduce(&mut repos, &ids, &mut state, challenge(LIVE));
        assert!(matches!(
            state.auth_prompt.unwrap().operation,
            AuthRetryOperation::RepoCommand { repo_id: LIVE, .. }
        ));
    }
}

#[test]
fn a_late_challenge_cannot_claim_the_prompt_after_close() {
    let _lock = super::super::staged_auth_test_lock();
    for close in close_actions() {
        let (mut repos, mut state) = setup();
        let ids = AtomicU64::new(4);
        reduce(&mut repos, &ids, &mut state, close);
        reduce(&mut repos, &ids, &mut state, challenge(CLOSED));
        assert!(state.auth_prompt.is_none());
        reduce(&mut repos, &ids, &mut state, challenge(LIVE));
        assert!(matches!(
            state.auth_prompt.unwrap().operation,
            AuthRetryOperation::RepoCommand { repo_id: LIVE, .. }
        ));
    }
}

#[test]
fn closing_preserves_surviving_and_clone_prompts() {
    for operation in [
        AuthRetryOperation::RepoCommand {
            repo_id: LIVE,
            command: RepoCommandKind::Push,
        },
        AuthRetryOperation::Clone {
            request: crate::model::CloneRequest {
                url: "https://example.com/repo".into(),
                dest: "/new".into(),
                options: Default::default(),
            },
        },
    ] {
        for close in close_actions() {
            let (mut repos, mut state) = setup();
            let validation = CancellationToken::new();
            state.auth_prompt = Some(AuthPromptState {
                generation: 10,
                challenge: None,
                status: AuthPromptStatus::Validating,
                kind: AuthPromptKind::UsernamePassword,
                output: None,
                operation: operation.clone(),
            });
            state.auth_validation_cancellation = Some(validation.clone());
            state.force_delete_branch_prompts = vec![ForceDeleteBranchPrompt {
                generation: 2,
                repo_id: LIVE,
                name: "work".into(),
            }];
            reduce(&mut repos, &AtomicU64::new(4), &mut state, close);
            assert_eq!(state.auth_prompt.unwrap().operation, operation);
            assert!(!validation.is_cancelled());
            assert_eq!(state.force_delete_branch_prompts[0].repo_id, LIVE);
        }
    }
}
