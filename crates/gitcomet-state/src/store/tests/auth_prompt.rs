use super::*;
use crate::model::{AuthPromptKind, AuthPromptState, AuthRetryOperation, CommitRequest};
use crate::msg::BranchOp;
use crate::msg::RepoCommandEffect;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::auth::{
    GitAuthKind, StagedGitAuth, clear_staged_git_auth, stage_git_auth, take_staged_git_auth,
};
use gitcomet_core::domain::Upstream;
use gitcomet_core::services::{ConflictSide, RemoteUrlKind, ResetMode};

mod feedback;
mod retirement;
mod validation;

fn assert_auth_attempt_is_recoverable(state: &AppState) {
    let feedback = &state.repos[0].feedback;
    assert!(feedback.last_error.is_none());
    let entry = feedback.command_log.last().expect("auth attempt logged");
    assert!(!entry.ok);
    assert!(entry.handled_by_prompt);
}

fn assert_terminal_failure(state: &AppState) {
    assert!(state.auth_prompt.is_none());
    let feedback = &state.repos[0].feedback;
    assert!(feedback.last_error.is_some());
    let entry = feedback.command_log.last().expect("failed attempt logged");
    assert!(!entry.ok);
    assert!(!entry.handled_by_prompt);
}

fn auth_error(message: &str) -> Error {
    Error::new(ErrorKind::Backend(message.to_string()))
}

fn setup_open_repo(repo_id: RepoId, workdir: &str) -> (RepositoryRuntimes, AppState) {
    let mut repos: RepositoryRuntimes = Default::default();
    repos.attach_repository_for_test(repo_id, Arc::new(DummyRepo::new(workdir)));

    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from(workdir),
        },
    ));
    state.active_repo = Some(repo_id);
    (repos, state)
}

#[test]
fn review_busy_annex_auth_retry_keeps_credentials_until_push_runs() {
    use gitcomet_core::large_files::LargeFileCommand as C;
    clear_staged_git_auth();
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    reduce(&mut repos, &id_alloc, &mut state, Msg::Push { repo_id });
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".into()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::LargeFile {
                command: C::AnnexPush { content: true },
            },
        },
    });
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some("alice".into()),
            secret: "test-token".into(),
        },
    );
    assert!(effects.is_empty(), "wait until the push finishes");
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Push,
            result: Ok(gitcomet_core::services::CommandOutput::default()),
        }),
    );
    let auth = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::RepoCommand(RepoCommandEffect::RunLargeFileCommand {
                command: C::AnnexPush { content: true },
                auth,
                ..
            }) => auth.as_ref(),
            _ => None,
        })
        .expect("the queued retry must keep its credentials");
    assert_eq!(auth.username.as_deref(), Some("alice"));
    assert_eq!(auth.secret, "test-token");
    clear_staged_git_auth();
}

/// With nothing busy to queue behind, a large-file retry runs at once; the
/// immediate effect must carry the credentials the user just typed.
#[test]
fn large_file_auth_retry_runs_with_the_submitted_credentials() {
    use gitcomet_core::large_files::LargeFileCommand as C;
    let context = gitcomet_core::services::SafePushAfterCommitContext {
        guard: Default::default(),
        amend: false,
        local_branch: Some("adjusted/main(unlocked)".into()),
        pre_head: None,
        post_head: None,
        hooks: gitcomet_core::services::GitHooks::Run,
    };
    for (operation, expected) in [
        (
            AuthRetryOperation::RepoCommand {
                repo_id: RepoId(1),
                command: RepoCommandKind::LargeFile {
                    command: C::LfsFetchAll,
                },
            },
            C::LfsFetchAll,
        ),
        (
            AuthRetryOperation::SafePushAfterCommit {
                repo_id: RepoId(1),
                context,
            },
            C::AnnexPush { content: false },
        ),
    ] {
        clear_staged_git_auth();
        let (mut repos, mut state) = setup_open_repo(RepoId(1), "/tmp/repo");
        let mut support = gitcomet_core::large_files::LargeFileSupport::default();
        support.annex.uuid = Some("here".into());
        state.repos[0].large_file_support = Loadable::Ready(Arc::new(support));
        state.repos[0].head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
        state.auth_prompt = Some(AuthPromptState {
            generation: 1,
            challenge: None,
            status: crate::model::AuthPromptStatus::AwaitingInput,
            kind: AuthPromptKind::UsernamePassword,
            output: Some("auth required".into()),
            operation,
        });
        let effects = reduce(
            &mut repos,
            &AtomicU64::new(1),
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: 1,
                username: Some("alice".into()),
                secret: "test-token".into(),
            },
        );
        let auth = effects
            .iter()
            .find(|effect| matches!(effect, Effect::RepoCommand(RepoCommandEffect::RunLargeFileCommand { command, .. }) if *command == expected))
            .unwrap_or_else(|| panic!("expected {expected:?}: {effects:?}"))
            .git_auth()
            .unwrap_or_else(|| panic!("{expected:?} must carry the credentials"));
        assert_eq!(auth.username.as_deref(), Some("alice"));
        assert_eq!(auth.secret, "test-token");
    }
    clear_staged_git_auth();
}

#[test]
fn safe_push_auth_retry_preserves_credentials_when_annex_takeover_is_queued() {
    use gitcomet_core::large_files::LargeFileCommand as C;
    clear_staged_git_auth();
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.uuid = Some("here".into());
    state.repos[0].large_file_support = Loadable::Ready(Arc::new(support));
    state.repos[0].head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
    let id_alloc = AtomicU64::new(1);
    reduce(&mut repos, &id_alloc, &mut state, Msg::Push { repo_id });
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".into()),
        operation: AuthRetryOperation::SafePushAfterCommit {
            repo_id,
            context: gitcomet_core::services::SafePushAfterCommitContext {
                guard: Default::default(),
                amend: false,
                local_branch: Some("adjusted/main(unlocked)".into()),
                pre_head: None,
                post_head: None,
                hooks: gitcomet_core::services::GitHooks::Run,
            },
        },
    });
    assert!(
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: 1,
                username: Some("alice".into()),
                secret: "test-token".into(),
            }
        )
        .is_empty()
    );
    assert_eq!(state.repos[0].pending.large_file_commands.len(), 1);
    assert_eq!(
        state.repos[0].pending.large_file_commands[0]
            .auth
            .as_ref()
            .map(|auth| auth.secret.as_str()),
        Some("test-token")
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::LargeFile {
                command: C::AnnexPush { content: false },
            },
            result: Ok(gitcomet_core::services::CommandOutput::default()),
        }),
    );
    assert!(effects.iter().any(|effect| matches!(effect, Effect::RepoCommand(RepoCommandEffect::RunLargeFileCommand { auth: Some(auth), .. }) if auth.secret == "test-token")));
    clear_staged_git_auth();
}

#[test]
fn repo_command_finished_auth_error_sets_username_password_prompt() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Push,
            result: Err(auth_error(
                "git push failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );

    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::UsernamePassword);
    assert!(
        prompt
            .output
            .as_deref()
            .is_some_and(|output| output.contains("could not read Username"))
    );
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::Push,
        }
    );
}

#[test]
fn repo_command_finished_auth_error_sets_passphrase_prompt() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Pull {
                mode: PullMode::Default,
            },
            result: Err(auth_error(
                "git pull failed: Enter passphrase for key '/home/user/.ssh/id_ed25519': terminal prompts disabled",
            )),
        }),
    );

    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::Passphrase);
    assert!(
        prompt
            .output
            .as_deref()
            .is_some_and(|output| output.contains("passphrase"))
    );
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::Pull {
                mode: PullMode::Default,
            },
        }
    );
}

#[test]
fn repo_command_finished_host_key_error_sets_host_verification_prompt() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Pull {
                mode: PullMode::Default,
            },
            result: Err(auth_error(
                "git pull --no-rebase origin main failed: Host key verification failed.\nAre you sure you want to continue connecting (yes/no/[fingerprint])?",
            )),
        }),
    );

    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::HostVerification);
    assert!(
        prompt
            .output
            .as_deref()
            .is_some_and(|output| output.contains("Host key verification failed"))
    );
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::Pull {
                mode: PullMode::Default,
            },
        }
    );
}

#[test]
fn repo_command_finished_non_auth_error_does_not_set_prompt() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Push,
            result: Err(auth_error(
                "git push failed: remote rejected because branch is protected",
            )),
        }),
    );

    assert_terminal_failure(&state);
}

#[test]
fn repo_command_finished_auth_error_does_not_prompt_for_non_replayable_commands() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    let commands = vec![
        RepoCommandKind::SaveWorktreeFile {
            path: PathBuf::from("README.md"),
            stage: true,
        },
        RepoCommandKind::StageHunk,
        RepoCommandKind::UnstageHunk,
        RepoCommandKind::ApplyWorktreePatch { reverse: false },
    ];

    for command in commands {
        state.auth_prompt = None;
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
                repo_id,
                command,
                result: Err(auth_error(
                    "git command failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
                )),
            }),
        );
        assert_terminal_failure(&state);
    }
}

#[test]
fn commit_finished_auth_error_uses_pending_retry_and_clears_it() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.repos[0].pending.commit_retry = Some(CommitRequest {
        push_plan: None,
        message: "ship it".to_string(),
        amend: false,
        push_after_commit: false,
        hooks: gitcomet_core::services::GitHooks::Run,
    });

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CommitFinished {
            shelve: None,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "ship it".to_string(),
                amend: false,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Run,
            },
            repo_id,
            result: Err(auth_error(
                "git commit failed: fatal: could not read Password for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );

    assert!(state.repos[0].pending.commit_retry.is_none());
    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::UsernamePassword);
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::Commit {
            shelve: None,
            repo_id,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "ship it".to_string(),
                amend: false,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Run
            }
        }
    );
}

#[test]
fn commit_amend_finished_auth_error_uses_pending_retry_with_amend() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.repos[0].pending.commit_retry = Some(CommitRequest {
        push_plan: None,
        message: "fixup".to_string(),
        amend: true,
        push_after_commit: false,
        hooks: gitcomet_core::services::GitHooks::Skip,
    });

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CommitFinished {
            shelve: None,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "fixup".to_string(),
                amend: true,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Skip,
            },
            repo_id,
            result: Err(auth_error(
                "git commit --amend failed: Enter passphrase for key '/home/user/.ssh/id_ed25519': terminal prompts disabled",
            )),
        }),
    );

    assert!(state.repos[0].pending.commit_retry.is_none());
    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::Passphrase);
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::Commit {
            shelve: None,
            repo_id,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "fixup".to_string(),
                amend: true,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Skip
            }
        }
    );
}

/// The auth retry replays the commit that failed, even when another commit
/// was started before the failure came back.
#[test]
fn commit_auth_retry_replays_the_failed_commit_not_the_latest_one() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let failed = CommitRequest {
        push_plan: None,
        message: "first".to_string(),
        amend: false,
        push_after_commit: false,
        hooks: gitcomet_core::services::GitHooks::Skip,
    };
    state.repos[0].pending.commit_retry = Some(CommitRequest {
        push_plan: None,
        message: "second".to_string(),
        amend: true,
        push_after_commit: false,
        hooks: gitcomet_core::services::GitHooks::Run,
    });

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CommitFinished {
            shelve: None,
            repo_id,
            request: failed.clone(),
            result: Err(auth_error(
                "git commit failed: Enter passphrase for key '/home/user/.ssh/id_ed25519': terminal prompts disabled",
            )),
        }),
    );

    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::Commit {
            shelve: None,
            repo_id,
            request: failed
        }
    );
}

fn confirmed_commit_context() -> gitcomet_core::services::SafePushAfterCommitContext {
    let push = gitcomet_core::branch_ops::PushHead {
        local_branch: "feat/login".into(),
        local_head: Some(CommitId("1".repeat(40).into())),
        destination: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        previous_upstream: None,
        set_upstream: false,
        check_default_branch: false,
        expected_destinations: None,
    };
    gitcomet_core::services::SafePushAfterCommitContext {
        local_branch: Some(push.local_branch.clone()),
        pre_head: push.local_head.clone(),
        post_head: Some(CommitId("2".repeat(40).into())),
        guard: gitcomet_core::services::CommitPushGuard::Expected(Arc::new(push)),
        amend: true,
        hooks: gitcomet_core::services::GitHooks::Run,
    }
}

#[test]
fn a_push_retry_cannot_switch_to_a_different_git_annex_branch() {
    let repo_id = RepoId(1);
    let context = confirmed_commit_context();
    let gitcomet_core::services::CommitPushGuard::Expected(push) = &context.guard else {
        unreachable!()
    };
    let target = gitcomet_core::services::SafePushAfterCommitTarget {
        guard: context.guard.clone(),
        remote: push.destination.remote.clone(),
        branch: push.destination.branch.clone(),
        local_branch: push.local_branch.clone(),
        local_head: context.post_head.clone().unwrap(),
    };
    for operation in [
        AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::BranchOp(BranchOp::PushHead(push.as_ref().clone())),
        },
        AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::PushAfterCommit {
                target,
                set_upstream: false,
                hooks: context.hooks,
            },
        },
        AuthRetryOperation::SafePushAfterCommit { repo_id, context },
    ] {
        let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
        state.repos[0].head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
        if let AuthRetryOperation::RepoCommand { command, .. } = &operation {
            state.submodule_push_override = Some(crate::model::SubmodulePushOverride {
                repo_id,
                push: command.clone(),
            });
        }
        state.auth_prompt = Some(AuthPromptState {
            generation: 1,
            challenge: None,
            status: crate::model::AuthPromptStatus::AwaitingInput,
            kind: AuthPromptKind::UsernamePassword,
            output: None,
            operation,
        });
        let effects = reduce(
            &mut repos,
            &AtomicU64::new(1),
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: 1,
                username: Some("alice".into()),
                secret: "test-token".into(),
            },
        );
        assert!(effects.is_empty(), "{effects:?}");
        assert!(state.submodule_push_override.is_none());
        let repo = &state.repos[0];
        assert!(repo.pending.large_file_commands.is_empty());
        assert_eq!(repo.push_in_flight, 0);
        assert!(
            repo.feedback
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("branch changed"))
        );
    }
}

#[test]
fn safe_push_after_commit_auth_error_uses_safe_push_retry() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let context = confirmed_commit_context();

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::SafePushAfterCommitFinished {
            repo_id,
            context: context.clone(),
            auth: None,
            result: Err(auth_error(
                "git fetch origin refs/heads/main failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );

    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::UsernamePassword);
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::SafePushAfterCommit { repo_id, context }
    );
}

#[test]
fn clone_finished_auth_error_sets_clone_retry_prompt() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let url = "https://example.com/private/repo.git".to_string();
    let dest = PathBuf::from("/tmp/private-repo");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: url.clone(),
                dest: dest.clone(),
                options: Default::default(),
            },
            result: Err(auth_error(
                "git clone failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );

    assert!(matches!(
        state.clone.as_ref().unwrap().status,
        CloneOpStatus::WaitingForAuthentication
    ));
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::UsernamePassword);
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::Clone {
            request: crate::model::CloneRequest {
                url,
                dest: dest.clone(),
                options: Default::default()
            }
        }
    );
    assert!(
        prompt
            .output
            .as_deref()
            .is_some_and(|output| output.contains("could not read Username"))
    );
}

#[test]
fn a_clone_that_stops_for_a_login_is_tried_again_with_its_own_options() {
    clear_staged_git_auth();
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let url = "https://example.com/private/repo.git".to_string();
    let dest = PathBuf::from("/tmp/private-repo");
    let options = crate::model::CloneOptions {
        branch: Some("release".to_owned()),
        no_tags: true,
        ..Default::default()
    };

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloneRepo {
            request: crate::model::CloneRequest {
                url: "https://example.com/another/repo.git".to_string(),
                dest: PathBuf::from("/tmp/another-repo"),
                options: Default::default(),
            },
        },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: url.clone(),
                dest: dest.clone(),
                options: options.clone(),
            },
            result: Err(auth_error(
                "git clone failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );
    let prompt = state.auth_prompt.clone().expect("expected auth prompt");
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::Clone {
            request: crate::model::CloneRequest {
                url: url.clone(),
                dest: dest.clone(),
                options: options.clone()
            }
        },
        "the options are the finished clone's, not those of the clone begun since"
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: prompt.generation,
            username: Some("alice".to_string()),
            secret: "password".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::CloneRepo { request: crate::model::CloneRequest { options: carried, .. }, .. }] if *carried == options
    ));
    clear_staged_git_auth();
}

#[test]
fn clone_finished_bare_ssh_publickey_error_is_terminal() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let url = "git@github.com:private/repo.git".to_string();
    let dest = PathBuf::from("/tmp/private-repo");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
            request: crate::model::CloneRequest {
                url: url.clone(),
                dest: dest.clone(),
                options: Default::default(),
            },
            result: Err(auth_error(
                "git clone failed: git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            )),
        }),
    );

    assert!(matches!(
        state.clone.as_ref().unwrap().status,
        CloneOpStatus::FinishedErr(_)
    ));
    assert!(state.auth_prompt.is_none());
}

#[test]
fn submit_auth_prompt_replays_repo_command_and_stages_trimmed_credentials() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::PushSetUpstream {
                remote: "origin".to_string(),
                branch: "main".to_string(),
            },
        },
    });

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some(" alice ".to_string()),
            secret: "token-123".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::PushSetUpstream {
            repo_id: RepoId(1),
            remote,
            branch,
            ..
        })] if remote == "origin" && branch == "main"
    ));
    assert!(state.auth_prompt.is_none());
    assert_eq!(state.repos[0].push_in_flight, 1);

    let staged = effects[0]
        .git_auth()
        .expect("staged auth should be present");
    assert_eq!(staged.kind, GitAuthKind::UsernamePassword);
    assert_eq!(staged.username.as_deref(), Some("alice"));
    assert_eq!(staged.secret, "token-123");
}

/// The batch remote delete is one effect carrying many branches, so it needs its
/// own auth slot filled on retry — a credential prompt answered here must not
/// replay the delete unauthenticated.
#[test]
fn submit_auth_prompt_stages_credentials_for_a_batch_remote_branch_delete() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::DeleteRemoteBranches {
                remote: "origin".to_string(),
                branches: vec!["feat/a".to_string(), "feat/b".to_string()],
            },
        },
    });

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some("alice".to_string()),
            secret: "token-123".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::DeleteRemoteBranches {
            repo_id: RepoId(1),
            remote,
            branches,
            ..
        })] if remote == "origin" && branches.len() == 2
    ));

    let staged = effects[0]
        .git_auth()
        .expect("staged auth should be present");
    assert_eq!(staged.kind, GitAuthKind::UsernamePassword);
    assert_eq!(staged.username.as_deref(), Some("alice"));
    assert_eq!(staged.secret, "token-123");
}

#[test]
fn submit_auth_prompt_replays_commit_and_commit_amend() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::Commit {
            shelve: None,
            repo_id,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "first".to_string(),
                amend: false,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Run,
            },
        },
    });
    let commit_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: None,
            secret: "passphrase".to_string(),
        },
    );
    assert!(matches!(
        commit_effects.as_slice(),
        [Effect::Commit { repo_id: RepoId(1), request: crate::model::CommitRequest { message, hooks: gitcomet_core::services::GitHooks::Run, .. }, .. }] if message == "first"
    ));
    let commit_auth = commit_effects[0]
        .git_auth()
        .expect("commit auth should be present");
    assert_eq!(commit_auth.kind, GitAuthKind::Passphrase);
    assert_eq!(commit_auth.secret, "passphrase");
    assert_eq!(
        state.repos[0].pending.commit_retry,
        Some(CommitRequest {
            push_plan: None,
            message: "first".to_string(),
            amend: false,
            push_after_commit: false,
            hooks: gitcomet_core::services::GitHooks::Run,
        })
    );

    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::Commit {
            shelve: None,
            repo_id,
            request: crate::model::CommitRequest {
                push_plan: None,
                message: "second".to_string(),
                amend: true,
                push_after_commit: false,
                hooks: gitcomet_core::services::GitHooks::Skip,
            },
        },
    });
    let amend_effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: None,
            secret: "passphrase".to_string(),
        },
    );
    assert!(
        matches!(
            amend_effects.as_slice(),
            [Effect::Commit { repo_id: RepoId(1), request: crate::model::CommitRequest { amend: true, message, hooks: gitcomet_core::services::GitHooks::Skip, .. }, .. }] if message == "second"
        ),
        "the replay keeps skipping hooks"
    );
    let amend_auth = amend_effects[0]
        .git_auth()
        .expect("amend auth should be present");
    assert_eq!(amend_auth.kind, GitAuthKind::Passphrase);
    assert_eq!(amend_auth.secret, "passphrase");
    assert_eq!(
        state.repos[0].pending.commit_retry,
        Some(CommitRequest {
            push_plan: None,
            message: "second".to_string(),
            amend: true,
            push_after_commit: false,
            hooks: gitcomet_core::services::GitHooks::Skip,
        })
    );
}

#[test]
fn submit_auth_prompt_replays_safe_push_after_commit() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let context = confirmed_commit_context();

    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::SafePushAfterCommit {
            repo_id,
            context: context.clone(),
        },
    });
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: None,
            secret: "passphrase".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::SafePushAfterCommit {
            repo_id: RepoId(1),
            context: emitted,
            ..
        })] if emitted == &context
    ));
    let auth = effects[0]
        .git_auth()
        .expect("safe push auth should be present");
    assert_eq!(auth.kind, GitAuthKind::Passphrase);
    assert_eq!(auth.secret, "passphrase");
}

#[test]
fn submit_auth_prompt_replays_clone_operation() {
    clear_staged_git_auth();

    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let url = "ssh://git@example.com/private/repo.git".to_string();
    let dest = PathBuf::from("/tmp/retry-clone");
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::Clone {
            request: crate::model::CloneRequest {
                url: url.clone(),
                dest: dest.clone(),
                options: Default::default(),
            },
        },
    });

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: None,
            secret: "passphrase".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::CloneRepo { request: crate::model::CloneRequest { url: effect_url, dest: effect_dest, .. }, .. }] if effect_url == &url && effect_dest == &dest
    ));
    assert!(state.auth_prompt.is_none());
    let staged = effects[0].git_auth().expect("clone auth should be present");
    assert_eq!(staged.kind, GitAuthKind::Passphrase);
    assert_eq!(staged.secret, "passphrase");
}

#[test]
fn submit_auth_prompt_host_verification_replays_repo_command_and_stages_confirmation() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::HostVerification,
        output: Some("Host key verification failed".to_string()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::FetchAll,
        },
    });

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: None,
            secret: " YES ".to_string(),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::FetchAll {
            repo_id: RepoId(1),
            ..
        })]
    ));
    assert!(state.auth_prompt.is_none());

    let staged = effects[0]
        .git_auth()
        .expect("staged auth should be present");
    assert_eq!(staged.kind, GitAuthKind::HostVerification);
    assert_eq!(staged.secret, "yes");
}

#[test]
fn submit_auth_prompt_validation_failure_keeps_inline_feedback() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    state.auth_prompt_generation = 1;
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::Push,
        },
    });

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some("   ".to_string()),
            secret: "token".to_string(),
        },
    );

    assert!(effects.is_empty());
    assert!(state.auth_prompt.is_some());
    let prompt = state.auth_prompt.as_ref().unwrap();
    assert!(matches!(
        &prompt.status,
        crate::model::AuthPromptStatus::Rejected { message }
            if message.contains("username cannot be empty")
    ));
    assert_eq!(prompt.generation, 2);
    let rejected_prompt = prompt.clone();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 2,
            username: Some("   ".to_string()),
            secret: "token".to_string(),
        },
    );
    assert!(effects.is_empty());
    let prompt = state.auth_prompt.as_ref().unwrap();
    assert_eq!(prompt.status, rejected_prompt.status);
    assert_eq!(prompt.output, rejected_prompt.output);
    assert_eq!(prompt.generation, 3);
    assert!(state.repos[0].feedback.diagnostics.is_empty());

    clear_staged_git_auth();
}

#[test]
fn submit_auth_prompt_without_prompt_is_noop() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some("alice".to_string()),
            secret: "secret".to_string(),
        },
    );

    assert!(effects.is_empty());
    assert!(state.auth_prompt.is_none());
    assert!(take_staged_git_auth().is_none());
}

#[test]
fn cancel_auth_prompt_clears_prompt_and_staged_auth() {
    if !gitcomet_core::test_support::child_test::in_isolated_auth_test(
        module_path!(),
        "cancel_auth_prompt_clears_prompt_and_staged_auth",
    ) {
        return;
    }
    clear_staged_git_auth();

    stage_git_auth(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".to_string()),
        secret: "token".to_string(),
    });

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: crate::model::AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::RepoCommand {
            repo_id,
            command: RepoCommandKind::Push,
        },
    });

    let effects = reduce(&mut repos, &id_alloc, &mut state, Msg::CancelAuthPrompt);

    assert!(effects.is_empty());
    assert!(state.auth_prompt.is_none());
    assert!(take_staged_git_auth().is_none());
}

#[test]
fn submit_auth_prompt_replays_expected_repo_command_mappings() {
    let replay_case = |command: RepoCommandKind| {
        clear_staged_git_auth();
        let repo_id = RepoId(1);
        let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
        let id_alloc = AtomicU64::new(1);
        state.auth_prompt = Some(AuthPromptState {
            generation: 1,
            challenge: None,
            status: crate::model::AuthPromptStatus::AwaitingInput,
            kind: AuthPromptKind::UsernamePassword,
            output: Some("auth required".to_string()),
            operation: AuthRetryOperation::RepoCommand { repo_id, command },
        });
        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: 1,
                username: Some("alice".to_string()),
                secret: "secret".to_string(),
            },
        );
        clear_staged_git_auth();
        effects
    };

    let fetch_effects = replay_case(RepoCommandKind::FetchAll);
    assert!(matches!(
        fetch_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::FetchAll {
            repo_id: RepoId(1),
            ..
        })]
    ));

    let pull_branch_effects = replay_case(RepoCommandKind::PullBranch {
        remote: "origin".to_string(),
        branch: "main".to_string(),
    });
    assert!(matches!(
        pull_branch_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::PullBranch {
            repo_id: RepoId(1),
            remote,
            branch,
            ..
        })] if remote == "origin" && branch == "main"
    ));

    let force_with_lease_effects = replay_case(RepoCommandKind::ForcePushWithLease {
        lease: gitcomet_core::services::ForcePushLease {
            check_default_branch: true,
            expected_destinations: None,
            remote: "origin".to_string(),
            branch: "main".to_string(),
            expected: CommitId("1111111111111111111111111111111111111111".into()),
            local_branch: "feat/login".to_string(),
            local_head: CommitId("2222222222222222222222222222222222222222".into()),
        },
    });
    assert!(matches!(
        force_with_lease_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::ForcePushWithLease {
            repo_id: RepoId(1),
            lease,
            ..
        })] if lease.remote == "origin" && lease.branch == "main" && lease.check_default_branch
    ));

    let push_after_commit_target = gitcomet_core::services::SafePushAfterCommitTarget {
        guard: confirmed_commit_context().guard,
        remote: "origin".to_string(),
        branch: "main".to_string(),
        local_branch: "feat/login".to_string(),
        local_head: CommitId("2222222222222222222222222222222222222222".into()),
    };
    let push_after_commit_effects = replay_case(RepoCommandKind::PushAfterCommit {
        target: push_after_commit_target.clone(),
        set_upstream: true,
        hooks: gitcomet_core::services::GitHooks::Run,
    });
    assert!(matches!(
        push_after_commit_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::PushAfterCommit {
            repo_id: RepoId(1),
            target,
            set_upstream: true,
            ..
        })] if target == &push_after_commit_target
    ));

    let unset_upstream_effects = replay_case(RepoCommandKind::BranchOp(BranchOp::UnsetUpstream {
        branch: "feature/current".to_string(),
    }));
    assert!(matches!(
        unset_upstream_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::BranchOp {
            repo_id: RepoId(1),
            op: BranchOp::UnsetUpstream { branch },
            auth: None,
        })] if branch == "feature/current"
    ));

    let set_upstream_effects = replay_case(RepoCommandKind::BranchOp(BranchOp::SetUpstream {
        branch: "feature/current".to_string(),
        upstream: Upstream {
            remote: "origin".to_string(),
            branch: "feature/current".to_string(),
        },
    }));
    assert!(matches!(
        set_upstream_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::BranchOp {
            repo_id: RepoId(1),
            op: BranchOp::SetUpstream { branch, upstream },
            auth: None,
        })] if branch == "feature/current"
            && upstream.remote == "origin"
            && upstream.branch == "feature/current"
    ));

    let reset_effects = replay_case(RepoCommandKind::Reset {
        mode: ResetMode::Mixed,
        target: "HEAD~1".to_string(),
    });
    assert!(matches!(
        reset_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::Reset {
            repo_id: RepoId(1),
            target,
            mode: ResetMode::Mixed,
        })] if target == "HEAD~1"
    ));

    let set_remote_url_effects = replay_case(RepoCommandKind::SetRemoteUrl {
        name: "origin".to_string(),
        url: "https://example.com/repo.git".to_string(),
        kind: RemoteUrlKind::Push,
    });
    assert!(matches!(
        set_remote_url_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::SetRemoteUrl {
            repo_id: RepoId(1),
            name,
            url,
            kind: RemoteUrlKind::Push,
            ..
        })] if name == "origin" && url == "https://example.com/repo.git"
    ));

    let checkout_conflict_effects = replay_case(RepoCommandKind::CheckoutConflict {
        path: PathBuf::from("conflicted.txt"),
        side: ConflictSide::Ours,
    });
    assert!(matches!(
        checkout_conflict_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::CheckoutConflictSide {
            repo_id: RepoId(1),
            path,
            side: ConflictSide::Ours,
        })] if path == &PathBuf::from("conflicted.txt")
    ));

    let remove_submodule_effects = replay_case(RepoCommandKind::RemoveSubmodule {
        path: PathBuf::from("vendor/lib"),
    });
    assert!(matches!(
        remove_submodule_effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::RemoveSubmodule {
            repo_id: RepoId(1),
            path,
        })] if path == &PathBuf::from("vendor/lib")
    ));

    // A revert is replayed whole with the staged auth: the backend resumes one
    // stopped at its commit step, and a `--no-commit` fetch failure reruns.
    for commit in [true, false] {
        let revert_effects = replay_case(RepoCommandKind::Revert {
            commit_id: gitcomet_core::domain::CommitId("deadbeef".into()),
            commit,
            mainline: Some(1),
            summary: "revert me".to_string(),
        });
        assert!(
            matches!(
                revert_effects.as_slice(),
                [Effect::RepoCommand(RepoCommandEffect::RevertCommit {
                    repo_id: RepoId(1),
                    commit: replayed,
                    mainline: Some(1),
                    auth: Some(_),
                    ..
                })] if *replayed == commit
            ),
            "commit={commit}: {revert_effects:?}"
        );
    }

    // A single pick is replayed whole too: one beside staged work rolled its
    // failed commit step back, and one stopped at the commit step resumes.
    for commit in [true, false] {
        let pick_effects = replay_case(RepoCommandKind::CherryPick {
            commit_id: gitcomet_core::domain::CommitId("deadbeef".into()),
            commit,
            mainline: None,
            summary: "pick me".to_string(),
        });
        assert!(
            matches!(
                pick_effects.as_slice(),
                [Effect::RepoCommand(RepoCommandEffect::CherryPickCommit {
                    repo_id: RepoId(1),
                    commit: replayed,
                    mainline: None,
                    auth: Some(_),
                    ..
                })] if *replayed == commit
            ),
            "commit={commit}: {pick_effects:?}"
        );
    }

    // A committing multi-pick continues git's paused sequencer; an
    // uncommitted one keeps no sequencer and is replayed whole.
    let multi_entries = vec![gitcomet_core::services::InteractiveRebaseEntry {
        action: gitcomet_core::services::InteractiveRebaseAction::Pick,
        commit_id: "deadbeef".to_string(),
        summary: "pick me".to_string(),
        message: "pick me".to_string(),
        new_message: None,
    }];
    let committing_multi_effects = replay_case(RepoCommandKind::InteractiveCherryPick {
        entries: multi_entries.clone(),
        commit: true,
    });
    assert!(
        matches!(
            committing_multi_effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::RebaseContinue {
                repo_id: RepoId(1),
                auth: Some(_),
            })]
        ),
        "{committing_multi_effects:?}"
    );
    let uncommitted_multi_effects = replay_case(RepoCommandKind::InteractiveCherryPick {
        entries: multi_entries.clone(),
        commit: false,
    });
    assert!(
        matches!(
            uncommitted_multi_effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::InteractiveCherryPick {
                repo_id: RepoId(1),
                entries,
                commit: false,
            })] if entries == &multi_entries
        ),
        "{uncommitted_multi_effects:?}"
    );

    // A failure before staging replays the apply; a commit failure carries
    // the checkpoint so the authenticated retry commits only that result.
    let apply_target = gitcomet_core::domain::ApplyChangeTarget::commit(
        gitcomet_core::domain::CommitId("deadbeef".into()),
        PathBuf::from("a.txt"),
    );
    let retry = gitcomet_core::domain::ApplyFileChangeRetry {
        target: apply_target.clone(),
        head: Some(CommitId("12345678".into())),
        index: Vec::new(),
    };
    for commit_retry in [None, Some(retry)] {
        let apply_effects = replay_case(RepoCommandKind::ApplyFileChange {
            commit_retry: commit_retry.clone(),
            target: apply_target.clone(),
            commit: true,
        });
        assert!(
            matches!(apply_effects.as_slice(), [Effect::RepoCommand(RepoCommandEffect::ApplyFileChange {
            commit_retry: replayed,
            repo_id: RepoId(1), target, commit: true, auth: Some(_),
        })] if target == &apply_target && replayed == &commit_retry),
            "{apply_effects:?}"
        );
    }

    let non_replayable_effects = replay_case(RepoCommandKind::StageHunk);
    assert!(non_replayable_effects.is_empty());
}

#[test]
fn revert_signing_passphrase_failure_sets_passphrase_prompt() {
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let command = RepoCommandKind::Revert {
        commit_id: gitcomet_core::domain::CommitId("deadbeef".into()),
        commit: true,
        mainline: None,
        summary: "revert me".to_string(),
    };

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: command.clone(),
            result: Err(auth_error(
                "git commit --no-verify -F MERGE_MSG failed: Enter passphrase for key '/home/user/.ssh/id_ed25519': terminal prompts disabled",
            )),
        }),
    );

    assert_auth_attempt_is_recoverable(&state);
    let prompt = state.auth_prompt.expect("expected auth prompt");
    assert_eq!(prompt.kind, AuthPromptKind::Passphrase);
    assert_eq!(
        prompt.operation,
        AuthRetryOperation::RepoCommand { repo_id, command }
    );
}

fn tag_remotes(names: &[&str]) -> crate::model::Loadable<Vec<gitcomet_core::domain::Remote>> {
    crate::model::Loadable::Ready(
        names
            .iter()
            .map(|name| gitcomet_core::domain::Remote {
                name: name.to_string(),
                url: None,
                default_branch: None,
            })
            .collect(),
    )
}

#[test]
fn a_late_tag_preview_timer_cannot_replace_the_current_push_destination() {
    use gitcomet_core::services::CancellationToken;
    use gitcomet_core::tag_push::{PushDestinations, TagPushMode, TagPushRequest};
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/tag-preview");
    let opening = state.repos[0].lifetime_id();
    state.repos[0].set_open(crate::model::Loadable::Ready(()));
    let current = PushDestinations::from_urls(["current"]);
    let mut timer = |state: &mut AppState, expected_destinations, cancellation| {
        reduce(
            &mut repos,
            &AtomicU64::new(1),
            state,
            Msg::PreviewTagPush {
                repo_id,
                opening,
                request: TagPushRequest {
                    check_default_branch: false,
                    previous_upstream: None,
                    expected_destinations,
                    mode: TagPushMode::All,
                    remote: "publish".into(),
                    branch: "main".into(),
                    local_branch: "main".into(),
                    head: gitcomet_core::domain::CommitId("1234567".into()),
                    set_upstream: false,
                },
                cancellation,
            },
        )
    };
    state.repos[0].set_remotes(tag_remotes(&["publish"]));
    state.repos[0].set_push_destinations([("publish".into(), current)].into());
    let live = CancellationToken::new();
    assert!(!timer(&mut state, Some(current), live.clone()).is_empty());
    for stale in [None, Some(PushDestinations::from_urls(["earlier"]))] {
        assert!(timer(&mut state, stale, CancellationToken::new()).is_empty());
        assert!(!live.is_cancelled());
    }
    state.repos[0].set_remotes(crate::model::Loadable::Loading);
    assert!(timer(&mut state, None, CancellationToken::new()).is_empty());
    state.repos[0].set_remotes(tag_remotes(&["origin"]));
    assert!(timer(&mut state, None, CancellationToken::new()).is_empty());
}

#[test]
fn tag_push_auth_retry_preserves_mode_destination_and_upstream_choice() {
    tag_auth_retry(false);
}

#[test]
fn tag_push_auth_retry_cannot_run_in_a_replaced_repository() {
    tag_auth_retry(true);
}

fn tag_auth_retry(replaced: bool) {
    use gitcomet_core::tag_push::{TagPushMode, TagPushRequest};
    clear_staged_git_auth();
    for mode in TagPushMode::ALL {
        let repo_id = RepoId(1);
        let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/tag-push-auth");
        state.repos[0].set_open(crate::model::Loadable::Ready(()));
        state.repos[0].set_remotes(tag_remotes(&["publish"]));
        let destination =
            gitcomet_core::tag_push::PushDestinations::from_urls(["origin", "mirror"]);
        state.repos[0].set_push_destinations([("publish".into(), destination)].into());
        let request = TagPushRequest {
            check_default_branch: false,
            previous_upstream: None,
            mode,
            expected_destinations: Some(destination),
            remote: "publish".into(),
            branch: "releases/stable".into(),
            local_branch: "main".into(),
            head: gitcomet_core::domain::CommitId("1234567".into()),
            set_upstream: true,
        };
        state.auth_prompt = Some(AuthPromptState {
            generation: 1,
            challenge: None,
            status: crate::model::AuthPromptStatus::AwaitingInput,
            kind: AuthPromptKind::UsernamePassword,
            output: Some("auth required".into()),
            operation: AuthRetryOperation::RepoCommand {
                repo_id,
                command: RepoCommandKind::PushWithTags {
                    push: crate::msg::TagPushCommand {
                        opening: state.repos[0].lifetime_id(),
                        request: request.clone(),
                    },
                },
            },
        });
        if replaced {
            state.repos[0].retire_repository_lifetime();
            state.repos[0].set_open(crate::model::Loadable::Ready(()));
            state.repos[0].set_remotes(tag_remotes(&["publish"]));
            state.repos[0].set_push_destinations([("publish".into(), destination)].into());
        }
        let effects = reduce(
            &mut repos,
            &AtomicU64::new(1),
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: 1,
                username: Some("alice".into()),
                secret: "test-token".into(),
            },
        );
        if replaced {
            assert!(
                effects.is_empty(),
                "a retry meant for an old opening must not stage credentials or push"
            );
            assert_eq!(state.repos[0].push_in_flight, 0);
            assert!(state.auth_prompt.is_none());
            continue;
        }
        assert!(
            matches!(effects.as_slice(), [Effect::RepoCommand(RepoCommandEffect::PushWithTags { push, .. })] if push.request == request && push.opening==state.repos[0].lifetime_id())
        );
        assert_eq!(effects[0].git_auth().unwrap().secret, "test-token");
        assert_eq!(state.repos[0].push_in_flight, 1);
        assert!(state.auth_prompt.is_none());
    }
    clear_staged_git_auth();
}

#[test]
fn tag_push_preview_discards_stale_results_and_does_not_start_auth_or_mark_push_in_flight() {
    use gitcomet_core::services::CancellationToken;
    use gitcomet_core::tag_push::{TagPushMode, TagPushPreview, TagPushRequest};
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/tag-preview");
    state.repos[0].set_open(crate::model::Loadable::Ready(()));
    let id_alloc = AtomicU64::new(1);
    state.repos[0].set_remotes(tag_remotes(&["origin", "publish"]));
    let mut request = TagPushRequest {
        check_default_branch: false,
        previous_upstream: None,
        expected_destinations: None,
        mode: TagPushMode::All,
        remote: "origin".into(),
        branch: "main".into(),
        local_branch: "main".into(),
        head: gitcomet_core::domain::CommitId("1234567".into()),
        set_upstream: true,
    };
    let opening = state.repos[0].lifetime_id();
    let old_token = CancellationToken::new();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::PreviewTagPush {
            repo_id,
            opening,
            request: request.clone(),
            cancellation: old_token.clone(),
        },
    );
    let [
        Effect::PreviewTagPush {
            generation: old_generation,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("preview expected")
    };
    let old_generation = *old_generation;
    request.remote = "publish".into();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::PreviewTagPush {
            repo_id,
            opening,
            request,
            cancellation: CancellationToken::new(),
        },
    );
    assert!(old_token.is_cancelled());
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::TagPushPreviewLoaded {
            repo_id,
            mode: TagPushMode::All,
            generation: old_generation,
            result: Ok(TagPushPreview::default()),
        }),
    );
    assert!(
        state.repos[0].tag_push_previews[1]
            .as_ref()
            .unwrap()
            .result
            .is_loading()
    );
    let generation = state.repos[0].tag_push_previews[1]
        .as_ref()
        .unwrap()
        .generation;
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::TagPushPreviewLoaded {
            repo_id,
            mode: TagPushMode::All,
            generation,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("authentication required".into()),
            )),
        }),
    );
    assert!(matches!(
        &state.repos[0].tag_push_previews[1].as_ref().unwrap().result,
        crate::model::Loadable::Error(_)
    ));
    assert!(state.auth_prompt.is_none());
    assert_eq!(state.repos[0].push_in_flight, 0);

    let previous = state.repos[0].tag_push_previews[1]
        .as_ref()
        .unwrap()
        .clone();
    state.repos[0].retire_repository_lifetime();
    assert!(previous.cancellation.is_cancelled());
    assert!(matches!(
        state.repos[0].tag_push_previews[1].as_ref().unwrap().result,
        crate::model::Loadable::NotLoaded
    ));

    let mut dispatch = |state: &mut AppState, opening| {
        reduce(
            &mut repos,
            &id_alloc,
            state,
            Msg::PreviewTagPush {
                repo_id,
                opening,
                request: previous.request.clone(),
                cancellation: CancellationToken::new(),
            },
        )
    };
    let next = state.repos[0].lifetime_id();
    state.repos[0].set_remotes(tag_remotes(&["publish"]));
    assert!(dispatch(&mut state, next).is_empty(), "still opening");
    state.repos[0].set_open(crate::model::Loadable::Ready(()));
    assert!(
        dispatch(&mut state, opening).is_empty(),
        "a late timer for the previous opening"
    );
    assert!(!dispatch(&mut state, next).is_empty());
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::TagPushPreviewLoaded {
            repo_id,
            mode: TagPushMode::All,
            generation,
            result: Ok(TagPushPreview::default()),
        }),
    );
    assert!(
        state.repos[0].tag_push_previews[1]
            .as_ref()
            .unwrap()
            .result
            .is_loading()
    );
}

/// A refspec fetch that needs credentials replays with exactly its remote
/// and refspecs, authenticated, like a full fetch.
#[test]
fn submit_auth_prompt_replays_a_refspec_fetch() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let command = RepoCommandKind::FetchRefspecs {
        remote: "origin".to_string(),
        refspecs: vec!["+refs/pull/7/head:refs/remotes/origin/pr/7".to_string()],
    };
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: command.clone(),
            result: Err(auth_error(
                "git fetch failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        }),
    );
    assert_eq!(
        state.auth_prompt.as_ref().map(|prompt| &prompt.operation),
        Some(&AuthRetryOperation::RepoCommand { repo_id, command })
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation: 1,
            username: Some("alice".to_string()),
            secret: "token".to_string(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::FetchRefspecs { remote, refspecs, .. })]
            if remote == "origin" && refspecs == &["+refs/pull/7/head:refs/remotes/origin/pr/7"]
    ));
    assert!(effects[0].git_auth().is_some());
    assert_eq!(state.repos[0].pull_in_flight, 1);
}

fn overridden(state: &AppState) -> Option<RepoId> {
    let skip = state.submodule_push_override.as_ref()?;
    assert_eq!(skip.push, RepoCommandKind::Push);
    Some(skip.repo_id)
}

/// "Push anyway" answers the push it was chosen for, and that push's retry
/// from a sign-in prompt is still that push; cancelling the sign-in ends it.
#[test]
fn push_anyway_keeps_its_override_through_the_sign_in_retry() {
    clear_staged_git_auth();
    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let push_anyway = |repos: &mut RepositoryRuntimes, state: &mut AppState| {
        reduce(
            repos,
            &id_alloc,
            state,
            Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
                repo_id,
                command: RepoCommandKind::Push,
                result: Err(Error::new(ErrorKind::UnpushedSubmodulePointers(
                    gitcomet_core::submodule_push::UnpushedSubmodulePointers(vec![
                        gitcomet_core::domain::SubmodulePointer {
                            path: PathBuf::from("mods/child"),
                            commit: CommitId("c".repeat(40).into()),
                        },
                    ]),
                ))),
            }),
        );
        let prompt = state.unpushed_submodules_prompt.clone().expect("prompt");
        let effects = reduce(
            repos,
            &id_alloc,
            state,
            Msg::AnswerUnpushedSubmodulesPrompt {
                prompt,
                answer: crate::model::UnpushedSubmodulesAnswer::PushAnyway,
            },
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::Push { .. })]
        ));
        assert_eq!(overridden(state), Some(repo_id));
    };
    let needs_sign_in = || {
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Push,
            result: Err(auth_error(
                "git push failed: fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            )),
        })
    };

    push_anyway(&mut repos, &mut state);
    reduce(&mut repos, &id_alloc, &mut state, needs_sign_in());
    let generation = state
        .auth_prompt
        .as_ref()
        .expect("sign-in prompt")
        .generation;
    assert_eq!(
        overridden(&state),
        Some(repo_id),
        "the retry is still the push the user chose"
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation,
            username: Some("alice".to_string()),
            secret: "token".to_string(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::Push {
            auth: Some(_),
            ..
        })]
    ));
    assert_eq!(overridden(&state), Some(repo_id));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::Push,
            result: Ok(CommandOutput::default()),
        }),
    );
    assert_eq!(state.submodule_push_override, None, "it answered one push");

    push_anyway(&mut repos, &mut state);
    reduce(&mut repos, &id_alloc, &mut state, needs_sign_in());
    assert!(state.auth_prompt.is_some());
    reduce(&mut repos, &id_alloc, &mut state, Msg::CancelAuthPrompt);
    assert_eq!(
        state.submodule_push_override, None,
        "a cancelled sign-in ends the push"
    );
    clear_staged_git_auth();
}

/// A failed commit gives the shelved changes back, so the sign-in retry of a
/// shelving commit shelves them again.
#[test]
fn a_shelving_commits_sign_in_retry_shelves_again() {
    clear_staged_git_auth();

    let repo_id = RepoId(1);
    let (mut repos, mut state) = setup_open_repo(repo_id, "/tmp/repo");
    let id_alloc = AtomicU64::new(1);
    let request = CommitRequest {
        push_plan: None,
        message: "ship".to_string(),
        amend: false,
        push_after_commit: true,
        hooks: gitcomet_core::services::GitHooks::Run,
    };
    let shelve = crate::model::SubmoduleShelve {
        paths: vec![std::path::PathBuf::from("vendor/lib")],
        message: "Shelved while committing repo: ship".to_string(),
    };

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CommitShelvingSubmodules {
            repo_id,
            request: request.clone(),
            shelve: shelve.clone(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::Commit { repo_id: RepoId(1), request: sent, shelve: Some(sent_shelve), auth: None, .. }]
            if *sent == request && *sent_shelve == shelve
    ));
    assert_eq!(state.repos[0].pending.commit_retry, Some(request.clone()));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::CommitFinished {
            shelve: Some(shelve.clone()),
            repo_id,
            request: request.clone(),
            result: Err(auth_error(
                "git commit failed: Enter passphrase for key '/home/user/.ssh/id_ed25519': terminal prompts disabled",
            )),
        }),
    );
    let generation = state
        .auth_prompt
        .as_ref()
        .expect("a sign-in prompt")
        .generation;
    let retry = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SubmitAuthPrompt {
            generation,
            username: None,
            secret: "passphrase".to_string(),
        },
    );
    assert!(matches!(
        retry.as_slice(),
        [Effect::Commit { request: sent, shelve: Some(sent_shelve), .. }]
            if *sent == request && *sent_shelve == shelve
    ));
}
