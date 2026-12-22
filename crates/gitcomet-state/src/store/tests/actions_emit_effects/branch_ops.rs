use super::*;
use crate::model::{AuthPromptKind, AuthRetryOperation};
use crate::msg::BranchOp;
use gitcomet_core::branch_ops::{FastForwardBranch, PushBranchTo};
use gitcomet_core::domain::Upstream;

const REPO: RepoId = RepoId(1);

fn commit(c: char) -> CommitId {
    CommitId(c.to_string().repeat(40).into())
}

fn fast_forward(fetch: bool) -> BranchOp {
    BranchOp::FastForward(FastForwardBranch {
        branch: "topic".into(),
        expected_tip: commit('a'),
        expected_worktree: None,
        upstream: Upstream {
            remote: "origin".into(),
            branch: "topic".into(),
        },
        fetch,
    })
}

fn push(new_tip: char) -> BranchOp {
    BranchOp::Push(PushBranchTo {
        check_default_branch: false,
        remote: "origin".into(),
        expected_destinations: None,
        remote_branch: "topic".into(),
        expected_remote_tip: Some(commit('a')),
        new_tip: commit(new_tip),
        local_branch: "topic".into(),
        local_tip: commit('c'),
        set_upstream: false,
    })
}

fn confirmed_push() -> BranchOp {
    BranchOp::PushHead(gitcomet_core::branch_ops::PushHead {
        previous_upstream: None,
        check_default_branch: false,
        local_branch: "feat/work".into(),
        local_head: Some(commit('c')),
        destination: Upstream {
            remote: "fork".into(),
            branch: "trunk".into(),
        },
        expected_destinations: Some(gitcomet_core::tag_push::PushDestinations::from_urls([
            "upstream",
        ])),
        set_upstream: false,
    })
}

#[test]
fn only_a_successful_head_push_clears_a_pending_force_lease() {
    let (mut repos, ids, mut state) = setup();
    state.repos[0].head_branch = Loadable::Ready("feat/work".into());
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::BranchOp {
            repo_id: REPO,
            op: confirmed_push(),
        },
    );
    assert!(state.repos[0].current_branch_push_in_flight());
    let lease = test_force_push_lease();
    state.repos[0].pending.force_push_lease = Some(lease.clone());
    finish(
        &mut repos,
        &ids,
        &mut state,
        confirmed_push(),
        Err(Error::new(ErrorKind::Backend("rejected".into()))),
    );
    assert!(!state.repos[0].current_branch_push_in_flight());
    assert_eq!(state.repos[0].pending.force_push_lease, Some(lease));
    finish(
        &mut repos,
        &ids,
        &mut state,
        confirmed_push(),
        Ok(CommandOutput::empty_success("git push")),
    );
    assert_eq!(state.repos[0].pending.force_push_lease, None);
}

fn setup() -> (RepositoryRuntimes, AtomicU64, AppState) {
    let mut repos: RepositoryRuntimes = Default::default();
    repos.attach_repository_for_test(REPO, Arc::new(DummyRepo::new("/tmp/repo")));
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(REPO);
    (repos, AtomicU64::new(1), state)
}

fn finish(
    repos: &mut RepositoryRuntimes,
    ids: &AtomicU64,
    state: &mut AppState,
    op: BranchOp,
    result: gitcomet_core::services::Result<CommandOutput>,
) -> Vec<Effect> {
    reduce(
        repos,
        ids,
        state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id: REPO,
            command: RepoCommandKind::BranchOp(op),
            result,
        }),
    )
}

#[test]
fn named_push_activity_follows_the_local_branch_without_hiding_a_toolbar_push() {
    let (mut repos, ids, mut state) = setup();
    state.repos[0].head_branch = Loadable::Ready("main".into());
    let mut op = push('b');
    let BranchOp::Push(request) = &mut op else {
        unreachable!()
    };
    request.remote_branch = "main".into();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::BranchOp {
            repo_id: REPO,
            op: op.clone(),
        },
    );
    assert_eq!(state.repos[0].push_in_flight, 1);
    assert!(!state.repos[0].current_branch_push_in_flight());
    state.repos[0].head_branch = Loadable::Ready("topic".into());
    assert!(state.repos[0].current_branch_push_in_flight());
    state.repos[0].head_branch = Loadable::Ready("main".into());
    reduce(&mut repos, &ids, &mut state, Msg::Push { repo_id: REPO });
    assert!(state.repos[0].current_branch_push_in_flight());
    finish(
        &mut repos,
        &ids,
        &mut state,
        op,
        Ok(CommandOutput::empty_success("git push")),
    );
    assert_eq!(state.repos[0].push_in_flight, 1);
    assert!(state.repos[0].current_branch_push_in_flight());
}

#[test]
fn branch_operations_run_as_commands_and_count_as_fetches_or_pushes() {
    let (mut repos, ids, mut state) = setup();
    for (op, pull, push_count) in [
        (fast_forward(true), 1, 0),
        (fast_forward(false), 2, 0),
        (push('c'), 2, 1),
    ] {
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::BranchOp {
                repo_id: REPO,
                op: op.clone(),
            },
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::BranchOp { repo_id: REPO, op: sent, auth: None })]
                if *sent == op
        ));
        assert_eq!(state.repos[0].pull_in_flight, pull);
        assert_eq!(state.repos[0].push_in_flight, push_count);
    }

    let output = |stdout: &str| CommandOutput {
        stdout: stdout.into(),
        ..CommandOutput::empty_success("git")
    };
    let effects = finish(
        &mut repos,
        &ids,
        &mut state,
        fast_forward(true),
        Ok(output("Fast-forwarded topic to aaaaaaaaaa.\n")),
    );
    assert!(!effects.is_empty(), "a finished command refreshes the repo");
    finish(
        &mut repos,
        &ids,
        &mut state,
        fast_forward(false),
        Ok(output("topic is already up to date.\n")),
    );
    finish(&mut repos, &ids, &mut state, push('c'), Ok(output("")));
    let repo = &state.repos[0];
    assert_eq!((repo.pull_in_flight, repo.push_in_flight), (0, 0));
    let summaries: Vec<_> = repo
        .feedback
        .command_log
        .iter()
        .map(|entry| entry.summary.as_str())
        .collect();
    assert_eq!(
        summaries,
        [
            "Branch topic: Fast-forwarded to origin/topic",
            "Branch topic: Already up to date",
            "topic → origin/topic: Pushed",
        ]
    );
}

#[test]
fn branch_operations_refresh_refs_and_history_without_rescanning_unchanged_files_or_tags() {
    for op in [fast_forward(false), fast_forward(true), push('b')] {
        let (mut repos, ids, mut state) = setup();
        let repo = &mut state.repos[0];
        repo.open = Loadable::Ready(());
        repo.set_tags(Loadable::Ready(Default::default()));
        repo.set_remote_tags(Loadable::Ready(Default::default()));
        let effects = finish(
            &mut repos,
            &ids,
            &mut state,
            op,
            Ok(CommandOutput::empty_success("git")),
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::LoadLog { .. }))
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::References(ReferenceEffect::LoadBranches { .. })
        )));
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::References(ReferenceEffect::LoadRemoteBranches { .. })
        )));
        assert!(!effects.iter().any(|effect| matches!(
            effect,
            Effect::Status(_)
                | Effect::References(
                    ReferenceEffect::LoadTags { .. } | ReferenceEffect::LoadRemoteTags { .. }
                )
        )));
    }
}

#[test]
fn a_published_branch_reports_an_unsaved_upstream() {
    let (mut repos, ids, mut state) = setup();
    finish(
        &mut repos,
        &ids,
        &mut state,
        push('c'),
        Ok(CommandOutput {
            stderr: "error: unable to write upstream branch configuration\n".into(),
            ..CommandOutput::empty_success("git push")
        }),
    );
    let feedback = &state.repos[0].feedback;
    assert!(feedback.last_error.is_none());
    assert_eq!(
        feedback.command_log.last().unwrap().summary,
        "topic → origin/topic: Pushed, but the upstream was not saved"
    );
}

#[test]
fn a_partial_push_names_its_commit_and_a_refusal_shows_as_the_error() {
    let (mut repos, ids, mut state) = setup();
    assert_eq!(push('b').label(), "Push up to commit");
    assert_eq!(push('b').detail(), "bbbbbbbbbb → origin/topic");
    assert_eq!(fast_forward(true).label(), "Fetch and fast-forward");
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::BranchOp {
            repo_id: REPO,
            op: push('b'),
        },
    );
    finish(
        &mut repos,
        &ids,
        &mut state,
        push('b'),
        Err(Error::new(ErrorKind::Backend(
            gitcomet_core::branch_ops::REMOTE_AHEAD.into(),
        ))),
    );
    let repo = &state.repos[0];
    assert_eq!(repo.push_in_flight, 0);
    assert!(state.auth_prompt.is_none());
    let error = repo.feedback.last_error.as_deref().unwrap_or_default();
    assert!(error.contains("Push up to commit"), "{error}");
}

#[test]
fn a_sign_in_failure_retries_the_same_request_with_the_credentials() {
    let _lock = super::super::staged_auth_test_lock();
    for expected in [fast_forward(true), confirmed_push()] {
        let (mut repos, ids, mut state) = setup();
        let failure =
            "fatal: could not read Username for 'https://example.com': terminal prompts disabled";
        finish(
            &mut repos,
            &ids,
            &mut state,
            expected.clone(),
            Err(Error::new(ErrorKind::Backend(failure.into()))),
        );
        let prompt = state.auth_prompt.clone().expect("a prompt");
        assert_eq!(prompt.kind, AuthPromptKind::UsernamePassword);
        assert_eq!(
            prompt.operation,
            AuthRetryOperation::RepoCommand {
                repo_id: REPO,
                command: RepoCommandKind::BranchOp(expected.clone()),
            }
        );
        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::SubmitAuthPrompt {
                generation: prompt.generation,
                username: Some("alice".into()),
                secret: "token".into(),
            },
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::BranchOp { op, auth: Some(_), .. })]
                if *op == expected
        ));
    }
}

#[test]
fn a_completion_for_a_closed_repository_is_dropped() {
    let (mut repos, ids, mut state) = setup();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::BranchOp {
            repo_id: REPO,
            op: fast_forward(true),
        },
    );
    state.repos.clear();
    let effects = finish(
        &mut repos,
        &ids,
        &mut state,
        fast_forward(true),
        Ok(CommandOutput::empty_success("git")),
    );
    assert!(effects.is_empty());
    assert!(state.auth_prompt.is_none());
}

#[test]
fn fast_forward_refreshes_the_linked_tab_without_switching_to_it() {
    let (mut repos, ids, mut state) = setup();
    let target_id = RepoId(2);
    let path = PathBuf::from("/tmp/linked");
    let mut tab = RepoState::new_opening(
        target_id,
        RepoSpec {
            workdir: path.clone(),
        },
    );
    tab.open = Loadable::Ready(());
    state.repos.push(tab);
    let mut op = fast_forward(true);
    let BranchOp::FastForward(request) = &mut op else {
        unreachable!()
    };
    request.expected_worktree = Some(path);
    let command = RepoCommandKind::BranchOp(op.clone());
    assert!(command.holds_mutation_gate());
    assert!(command.requires_exclusive_worktree_access());
    let effects = finish(
        &mut repos,
        &ids,
        &mut state,
        op,
        Ok(CommandOutput::empty_success("git")),
    );
    assert_eq!(state.active_repo, Some(REPO));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadHeadBranch {repo_id}) if *repo_id == target_id)));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadWorktrees { repo_id: REPO }))
    );
}

#[test]
fn closing_the_origin_during_fetch_still_refreshes_the_updated_checkout() {
    let (mut repos, ids, mut state) = setup();
    let target_id = RepoId(2);
    let path = PathBuf::from("/tmp/linked");
    let mut target = RepoState::new_opening(
        target_id,
        RepoSpec {
            workdir: path.clone(),
        },
    );
    target.open = Loadable::Ready(());
    state.repos = vec![target];
    state.active_repo = Some(target_id);
    let BranchOp::FastForward(mut request) = fast_forward(true) else {
        unreachable!()
    };
    request.expected_worktree = Some(path);
    let effects = finish(
        &mut repos,
        &ids,
        &mut state,
        BranchOp::FastForward(request),
        Ok(CommandOutput::empty_success("git")),
    );
    assert_eq!(state.repos[0].local_worktree_write_rev, 1);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadHeadBranch {repo_id}) if *repo_id == target_id)));
}

#[test]
fn a_failed_linked_fast_forward_still_refreshes_the_linked_tab() {
    let (mut repos, ids, mut state) = setup();
    let target_id = RepoId(2);
    let path = PathBuf::from("/tmp/linked");
    let mut tab = RepoState::new_opening(
        target_id,
        RepoSpec {
            workdir: path.clone(),
        },
    );
    tab.open = Loadable::Ready(());
    state.repos.push(tab);
    let BranchOp::FastForward(mut request) = fast_forward(false) else {
        unreachable!()
    };
    request.expected_worktree = Some(path);

    let effects = finish(
        &mut repos,
        &ids,
        &mut state,
        BranchOp::FastForward(request),
        Err(Error::new(ErrorKind::Backend(
            "git merge stopped after writing the index".into(),
        ))),
    );

    assert_eq!(state.repos[1].local_worktree_write_rev, 1);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::References(ReferenceEffect::LoadHeadBranch {repo_id}) if *repo_id == target_id)));
}

fn annex_repo(state: &mut AppState, head: &str) {
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.uuid = Some("u".into());
    support.annex.has_annex_branch = true;
    state.repos[0].large_file_support = Loadable::Ready(Arc::new(support));
    state.repos[0].head_branch = Loadable::Ready(head.to_string());
}

fn on_branch(mut op: BranchOp, branch: &str) -> BranchOp {
    match &mut op {
        BranchOp::Push(request) => request.local_branch = branch.into(),
        BranchOp::FastForward(request) => request.branch = branch.into(),
        BranchOp::PushHead(_) | BranchOp::SetUpstream { .. } | BranchOp::UnsetUpstream { .. } => {
            unreachable!()
        }
    }
    op
}

#[test]
fn plain_git_never_pushes_or_fast_forwards_an_adjusted_annex_branch() {
    const ADJUSTED: &str = "adjusted/main(unlocked)";
    for head in [ADJUSTED, "main"] {
        for op in [push('b'), fast_forward(true), fast_forward(false)] {
            let (mut repos, ids, mut state) = setup();
            annex_repo(&mut state, head);

            let effects = reduce(
                &mut repos,
                &ids,
                &mut state,
                Msg::BranchOp {
                    repo_id: REPO,
                    op: on_branch(op, ADJUSTED),
                },
            );

            assert!(effects.is_empty(), "on {head}: {effects:?}");
            let repo = &state.repos[0];
            assert_eq!((repo.push_in_flight, repo.pull_in_flight), (0, 0));
            let error = repo.feedback.last_error.as_deref().unwrap_or_default();
            assert!(
                error.contains("git-annex adjusted branch") && error.contains("main"),
                "on {head}: {error}"
            );
        }
    }
}

#[test]
fn an_ordinary_branch_beside_an_adjusted_checkout_still_pushes() {
    let (mut repos, ids, mut state) = setup();
    annex_repo(&mut state, "adjusted/main(unlocked)");

    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::BranchOp {
            repo_id: REPO,
            op: push('b'),
        },
    );

    assert!(
        matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::BranchOp { .. })]
        ),
        "{effects:?}"
    );
}
