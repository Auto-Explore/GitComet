//! The unpushed-submodule push guard from push to prompt and back.

use super::repository_operations::apply_effect_with_state_for_test;
use super::*;
use crate::model::{SubmodulePushOverride, UnpushedSubmodulesAnswer, UnpushedSubmodulesPrompt};
use crate::msg::{BranchOp, GitFlowCommandKind, GitFlowRun, InternalMsg, RepoCommandEffect};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::branch_ops::PushBranchTo;
use gitcomet_core::domain::SubmodulePointer;
use gitcomet_core::services::{ForcePushLease, GitHooks, SafePushAfterCommitTarget};
use gitcomet_core::submodule_push::UnpushedSubmodulePointers;

fn pointer() -> SubmodulePointer {
    SubmodulePointer {
        path: PathBuf::from("mods/child"),
        commit: CommitId("c".repeat(40).into()),
    }
}

fn head() -> CommitId {
    CommitId("h".repeat(40).into())
}

/// Every commit it would push records a submodule commit its remote lacks;
/// it records each push that reaches Git.
struct UnpushedSubmoduleRepo {
    inner: DummyRepo,
    checked_tips: Arc<Mutex<Vec<CommitId>>>,
    pushes: Arc<Mutex<Vec<String>>>,
    submodule_push_fails: bool,
    /// The worktree that has every other branch checked out. This checkout's
    /// submodule clones then lack the commits made there, so it finds none.
    linked_checkout: Option<(PathBuf, Option<Arc<dyn GitRepository>>)>,
}

impl UnpushedSubmoduleRepo {
    fn record(&self, push: String) -> Result<CommandOutput> {
        self.pushes.lock().unwrap().push(push);
        Ok(CommandOutput::empty_success("git push"))
    }
}

impl GitRepository for UnpushedSubmoduleRepo {
    fn spec(&self) -> &RepoSpec {
        self.inner.spec()
    }
    fn log_head_page(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.inner.log_head_page(limit, cursor, cancellation)
    }
    fn commit_details(&self, id: &CommitId) -> Result<CommitDetails> {
        self.inner.commit_details(id)
    }
    fn reflog_head(&self, limit: usize) -> Result<Vec<ReflogEntry>> {
        self.inner.reflog_head(limit)
    }
    fn current_branch(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<String> {
        self.inner.current_branch(cancellation)
    }
    fn list_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        self.inner.list_branches(cancellation)
    }
    fn list_remotes(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Remote>> {
        self.inner.list_remotes(cancellation)
    }
    fn list_remote_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        self.inner.list_remote_branches(cancellation)
    }
    fn status(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<RepoStatus> {
        self.inner.status(cancellation)
    }
    fn diff_unified(&self, target: &DiffTarget) -> Result<String> {
        self.inner.diff_unified(target)
    }
    fn create_branch(&self, name: &str, target: &CommitId) -> Result<()> {
        self.inner.create_branch(name, target)
    }
    fn delete_branch(&self, name: &str) -> Result<()> {
        self.inner.delete_branch(name)
    }
    fn checkout_branch(&self, name: &str) -> Result<()> {
        self.inner.checkout_branch(name)
    }
    fn checkout_commit(&self, id: &CommitId) -> Result<()> {
        self.inner.checkout_commit(id)
    }
    fn stash_create(&self, message: &str, include_untracked: bool) -> Result<()> {
        self.inner.stash_create(message, include_untracked)
    }
    fn stash_list(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        self.inner.stash_list(cancellation)
    }
    fn stash_apply(&self, commit: &CommitId) -> Result<()> {
        self.inner.stash_apply(commit)
    }
    fn stash_drop(&self, index: usize) -> Result<()> {
        self.inner.stash_drop(index)
    }
    fn stage(&self, paths: &[&Path]) -> Result<()> {
        self.inner.stage(paths)
    }
    fn unstage(&self, paths: &[&Path]) -> Result<()> {
        self.inner.unstage(paths)
    }
    fn commit_with_outcome(
        &self,
        message: &str,
    ) -> Result<gitcomet_core::services::CommitOperationOutcome> {
        self.inner.commit_with_outcome(message)
    }
    fn fetch_all(&self, prune: bool) -> Result<CommandOutput> {
        self.inner.fetch_all(prune)
    }
    fn pull(
        &self,
        mode: PullMode,
        scope: gitcomet_core::services::PullFetchScope,
    ) -> Result<CommandOutput> {
        self.inner.pull(mode, scope)
    }
    fn discard_worktree_changes_with_submodules(
        &self,
        paths: &[&Path],
        policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
        target: gitcomet_core::submodule_checkout::DiscardTarget,
    ) -> Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport> {
        self.inner
            .discard_worktree_changes_with_submodules(paths, policy, target)
    }
    fn head_commit_id(&self) -> Result<Option<CommitId>> {
        Ok(Some(head()))
    }
    fn unpushed_submodule_pointers(&self, tips: &[CommitId]) -> Result<Vec<SubmodulePointer>> {
        assert!(!tips.is_empty(), "the check names what it pushes");
        self.checked_tips.lock().unwrap().extend_from_slice(tips);
        Ok(if self.linked_checkout.is_some() {
            Vec::new()
        } else {
            vec![pointer()]
        })
    }
    fn branch_checked_out_in_other_worktree(&self, _name: &str) -> Result<Option<PathBuf>> {
        Ok(self.linked_checkout.as_ref().map(|(path, _)| path.clone()))
    }
    fn open_worktree(&self, path: &Path) -> Result<Arc<dyn GitRepository>> {
        let (linked, repo) = self.linked_checkout.as_ref().expect("a linked checkout");
        assert_eq!(path, linked);
        repo.clone()
            .ok_or_else(|| Error::new(ErrorKind::Backend("the worktree is gone".into())))
    }
    fn push_head_with_output(
        &self,
        request: &gitcomet_core::branch_ops::PushHead,
    ) -> Result<CommandOutput> {
        self.record(format!(
            "push {} {}/{}",
            request.local_head.as_ref().expect("a pinned tip"),
            request.destination.remote,
            request.destination.branch
        ))
    }
    fn push_branch_to_with_output(&self, request: &PushBranchTo) -> Result<CommandOutput> {
        self.record(format!("push {}", request.new_tip))
    }
    fn push_with_output(&self) -> Result<CommandOutput> {
        self.record("push".to_string())
    }
    fn push_set_upstream_with_output(&self, remote: &str, branch: &str) -> Result<CommandOutput> {
        self.record(format!("push --set-upstream {remote} {branch}"))
    }
    fn push_force_with_output(&self) -> Result<CommandOutput> {
        self.record("push --force".to_string())
    }
    fn push_force_with_lease_with_output(&self, lease: &ForcePushLease) -> Result<CommandOutput> {
        self.record(format!("push --force-with-lease {}", lease.branch))
    }
    fn push_after_commit_with_hooks(
        &self,
        target: &SafePushAfterCommitTarget,
        _set_upstream: bool,
        _hooks: GitHooks,
    ) -> Result<CommandOutput> {
        self.record(format!("push after commit {}", target.branch))
    }
    fn push_with_tags(
        &self,
        request: &gitcomet_core::tag_push::TagPushRequest,
    ) -> Result<CommandOutput> {
        self.record(format!("push {} with tags", request.branch))
    }
    fn push_submodule_commit_with_output(
        &self,
        pointer: &SubmodulePointer,
    ) -> Result<CommandOutput> {
        if self.submodule_push_fails {
            return Err(Error::new(ErrorKind::Backend("rejected".into())));
        }
        self.record(format!("push submodule {}", pointer.path.display()))
    }
}

struct Fixture {
    repos: RepositoryRuntimes,
    state: AppState,
    checked_tips: Arc<Mutex<Vec<CommitId>>>,
    pushes: Arc<Mutex<Vec<String>>>,
}

const REPO: RepoId = RepoId(1);

fn fixture_with(submodule_push_fails: bool) -> Fixture {
    fixture_beside(submodule_push_fails, None)
}

/// A repository whose other branches are checked out in a linked worktree
/// with its own submodule clones, and the pushes that reach those clones.
fn linked_fixture() -> (Fixture, Arc<Mutex<Vec<String>>>) {
    let linked_pushes = Arc::new(Mutex::new(Vec::new()));
    let linked: Arc<dyn GitRepository> = Arc::new(UnpushedSubmoduleRepo {
        inner: DummyRepo::new("/tmp/app-linked"),
        checked_tips: Arc::default(),
        pushes: Arc::clone(&linked_pushes),
        submodule_push_fails: false,
        linked_checkout: None,
    });
    let fixture = fixture_beside(
        false,
        Some((PathBuf::from("/tmp/app-linked"), Some(linked))),
    );
    (fixture, linked_pushes)
}

fn fixture_beside(
    submodule_push_fails: bool,
    linked_checkout: Option<(PathBuf, Option<Arc<dyn GitRepository>>)>,
) -> Fixture {
    let pushes = Arc::new(Mutex::new(Vec::new()));
    let checked_tips = Arc::new(Mutex::new(Vec::new()));
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(
        REPO,
        Arc::new(UnpushedSubmoduleRepo {
            inner: DummyRepo::new("/tmp/app"),
            checked_tips: Arc::clone(&checked_tips),
            pushes: Arc::clone(&pushes),
            submodule_push_fails,
            linked_checkout,
        }),
    );
    let mut state = AppState::test_default();
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: PathBuf::from("/tmp/app"),
        },
    );
    repo.open = Loadable::Ready(());
    state.repos.push(repo);
    state.active_repo = Some(REPO);
    Fixture {
        repos,
        state,
        checked_tips,
        pushes,
    }
}

fn fixture() -> Fixture {
    fixture_with(false)
}

impl Fixture {
    fn run(&mut self, effect: Effect) -> Vec<Effect> {
        let executor = super::super::executor::TaskExecutor::new(1);
        let backend: Arc<dyn GitBackend> = Arc::new(PanicOpenBackend);
        apply_effect_with_state_for_test(
            &executor,
            &backend,
            &mut self.repos,
            &mut self.state,
            effect,
        )
    }

    /// Reduces `msg` and runs the one effect it asks for.
    fn run_msg(&mut self, msg: Msg) -> Vec<Effect> {
        let mut effects = reduce(&mut self.repos, &AtomicU64::new(9700), &mut self.state, msg);
        assert_eq!(effects.len(), 1, "one effect: {effects:?}");
        self.run(effects.remove(0))
    }

    fn pushes(&self) -> Vec<String> {
        self.pushes.lock().unwrap().clone()
    }

    fn prompt(&self) -> UnpushedSubmodulesPrompt {
        self.state
            .unpushed_submodules_prompt
            .clone()
            .expect("the push stopped")
    }

    /// Opens the prompt for `push` as the stopped push's finish would.
    fn stopped(&mut self, push: RepoCommandKind) -> UnpushedSubmodulesPrompt {
        reduce(
            &mut self.repos,
            &AtomicU64::new(1),
            &mut self.state,
            Msg::Internal(InternalMsg::RepoCommandFinished {
                repo_id: REPO,
                command: push,
                result: Err(Error::new(ErrorKind::UnpushedSubmodulePointers(
                    UnpushedSubmodulePointers(vec![pointer()]),
                ))),
            }),
        );
        self.prompt()
    }

    fn answer(&mut self, answer: UnpushedSubmodulesAnswer) -> Vec<Effect> {
        let prompt = self.prompt();
        self.run_msg(Msg::AnswerUnpushedSubmodulesPrompt { prompt, answer })
    }
}

fn lease() -> ForcePushLease {
    ForcePushLease {
        check_default_branch: false,
        expected_destinations: None,
        remote: "origin".into(),
        branch: "topic".into(),
        expected: CommitId("e".repeat(40).into()),
        local_branch: "topic".into(),
        local_head: head(),
    }
}

fn after_commit_target() -> SafePushAfterCommitTarget {
    SafePushAfterCommitTarget {
        guard: Default::default(),
        remote: "origin".into(),
        branch: "topic".into(),
        local_branch: "topic".into(),
        local_head: head(),
    }
}

#[test]
fn every_guarded_push_stops_before_git_and_opens_the_prompt() {
    let set_upstream = RepoCommandKind::PushSetUpstream {
        remote: "origin".into(),
        branch: "topic".into(),
    };
    let after_commit = RepoCommandKind::PushAfterCommit {
        target: after_commit_target(),
        set_upstream: true,
        hooks: GitHooks::Skip,
    };
    for (msg, stopped) in [
        (Msg::Push { repo_id: REPO }, RepoCommandKind::Push),
        (Msg::ForcePush { repo_id: REPO }, RepoCommandKind::ForcePush),
        (
            Msg::ForcePushWithLease {
                repo_id: REPO,
                lease: lease(),
            },
            RepoCommandKind::ForcePushWithLease { lease: lease() },
        ),
        (
            Msg::PushSetUpstream {
                repo_id: REPO,
                remote: "origin".into(),
                branch: "topic".into(),
            },
            set_upstream,
        ),
        (
            Msg::PushAfterCommit {
                repo_id: REPO,
                target: after_commit_target(),
                set_upstream: true,
                hooks: GitHooks::Skip,
            },
            after_commit,
        ),
    ] {
        let mut fixture = fixture();
        fixture.run_msg(msg);
        let prompt = fixture.prompt();
        assert_eq!(prompt.push, stopped);
        assert_eq!(prompt.pointers, vec![pointer()]);
        assert!(fixture.pushes().is_empty(), "nothing reached Git");
        let repo = &fixture.state.repos[0];
        assert_eq!(repo.push_in_flight, 0);
        assert_eq!(
            repo.feedback.last_error, None,
            "the prompt says it, not an error banner"
        );
    }
}

#[test]
fn a_confirmed_push_keeps_its_tip_and_destination_through_submodule_recovery() {
    let mut fixture = fixture();
    let op = BranchOp::PushHead(gitcomet_core::branch_ops::PushHead {
        previous_upstream: None,
        check_default_branch: false,
        local_branch: "feature".into(),
        local_head: Some(head()),
        destination: gitcomet_core::domain::Upstream {
            remote: "fork".into(),
            branch: "stable".into(),
        },
        expected_destinations: None,
        set_upstream: false,
    });
    fixture.run_msg(Msg::BranchOp {
        repo_id: REPO,
        op: op.clone(),
    });
    assert_eq!(fixture.prompt().push, RepoCommandKind::BranchOp(op));
    assert!(fixture.pushes().is_empty());
    assert_eq!(fixture.state.repos[0].push_in_flight, 0);
    fixture.answer(UnpushedSubmodulesAnswer::PushAnyway);
    assert_eq!(
        fixture.pushes(),
        vec![format!("push {} fork/stable", head())]
    );
    assert_eq!(*fixture.checked_tips.lock().unwrap(), vec![head()]);
    assert_eq!(fixture.state.submodule_push_override, None);
}

fn push_up_to(selected: &CommitId) -> BranchOp {
    BranchOp::Push(PushBranchTo {
        check_default_branch: false,
        remote: "origin".into(),
        expected_destinations: None,
        remote_branch: "topic".into(),
        expected_remote_tip: Some(CommitId("a".repeat(40).into())),
        new_tip: selected.clone(),
        local_branch: "topic".into(),
        local_tip: head(),
        set_upstream: false,
    })
}

#[test]
fn a_partial_push_checks_and_retries_only_the_selected_commit() {
    let mut fixture = fixture();
    let selected = CommitId("b".repeat(40).into());
    let op = push_up_to(&selected);
    fixture.run_msg(Msg::BranchOp {
        repo_id: REPO,
        op: op.clone(),
    });
    assert_eq!(fixture.prompt().push, RepoCommandKind::BranchOp(op));
    assert!(fixture.pushes().is_empty());

    fixture.answer(UnpushedSubmodulesAnswer::PushAnyway);
    assert_eq!(fixture.pushes(), vec![format!("push {selected}")]);
    assert_eq!(*fixture.checked_tips.lock().unwrap(), vec![selected]);
    assert_eq!(fixture.state.submodule_push_override, None);
}

#[test]
fn a_named_push_checks_and_pushes_submodules_where_the_branch_is_checked_out() {
    let (mut fixture, linked_pushes) = linked_fixture();
    let op = push_up_to(&head());

    fixture.run_msg(Msg::BranchOp {
        repo_id: REPO,
        op: op.clone(),
    });

    assert_eq!(fixture.prompt().pointers, vec![pointer()]);
    assert!(fixture.pushes().is_empty(), "nothing reached Git");

    let followups = fixture.answer(UnpushedSubmodulesAnswer::PushSubmodulesFirst);

    assert_eq!(
        *linked_pushes.lock().unwrap(),
        vec!["push submodule mods/child"]
    );
    assert!(
        fixture.pushes().is_empty(),
        "this checkout lacks the commit"
    );
    assert!(
        followups.iter().any(|effect| matches!(
            effect,
            Effect::RepoCommand(RepoCommandEffect::BranchOp { op: retried, .. }) if *retried == op
        )),
        "the stopped push runs again: {followups:?}"
    );
}

#[test]
fn a_named_push_stops_when_the_checkout_holding_the_branch_cannot_be_opened() {
    let mut fixture = fixture_beside(false, Some((PathBuf::from("/tmp/app-linked"), None)));
    let op = push_up_to(&head());

    fixture.run_msg(Msg::BranchOp {
        repo_id: REPO,
        op: op.clone(),
    });

    assert!(fixture.pushes().is_empty(), "nothing reached Git");
    let error = fixture.state.repos[0].feedback.last_error.clone();
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("the worktree is gone")),
        "{error:?}"
    );

    fixture.stopped(RepoCommandKind::BranchOp(op));
    fixture.answer(UnpushedSubmodulesAnswer::PushAnyway);
    assert_eq!(fixture.pushes(), vec![format!("push {}", head())]);
}

#[test]
fn a_push_with_tags_stops_before_git() {
    let mut fixture = fixture();
    let opening = fixture.state.repos[0].lifetime_id();
    let push = crate::msg::TagPushCommand {
        opening,
        request: gitcomet_core::tag_push::TagPushRequest {
            check_default_branch: false,
            previous_upstream: None,
            mode: gitcomet_core::tag_push::TagPushMode::FollowAnnotated,
            remote: "origin".into(),
            expected_destinations: None,
            branch: "topic".into(),
            local_branch: "topic".into(),
            head: head(),
            set_upstream: false,
        },
    };
    fixture.run(Effect::RepoCommand(RepoCommandEffect::PushWithTags {
        repo_id: REPO,
        push: push.clone(),
        auth: None,
    }));
    assert_eq!(
        fixture.prompt().push,
        RepoCommandKind::PushWithTags { push }
    );
    assert!(fixture.pushes().is_empty(), "nothing reached Git");
}

#[test]
fn push_anyway_runs_the_stopped_push_once_past_the_check() {
    let mut fixture = fixture();
    fixture.stopped(RepoCommandKind::PushSetUpstream {
        remote: "origin".into(),
        branch: "topic".into(),
    });

    fixture.answer(UnpushedSubmodulesAnswer::PushAnyway);

    assert_eq!(fixture.pushes(), vec!["push --set-upstream origin topic"]);
    assert_eq!(fixture.state.unpushed_submodules_prompt, None);
    assert_eq!(
        fixture.state.submodule_push_override, None,
        "it answered one push"
    );
    fixture.run_msg(Msg::Push { repo_id: REPO });
    assert_eq!(fixture.pushes().len(), 1, "the next push is checked again");
}

#[test]
fn push_submodules_first_pushes_them_then_the_stopped_push() {
    let mut fixture = fixture();
    fixture.stopped(RepoCommandKind::ForcePushWithLease { lease: lease() });

    let followups = fixture.answer(UnpushedSubmodulesAnswer::PushSubmodulesFirst);

    assert_eq!(fixture.pushes(), vec!["push submodule mods/child"]);
    assert!(
        matches!(
            followups.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::ForcePushWithLease { lease: pushed, .. })]
                if *pushed == lease()
        ),
        "{followups:?}"
    );
    assert_eq!(
        fixture.state.submodule_push_override, None,
        "the stopped push is checked again"
    );
    assert_eq!(fixture.state.repos[0].push_in_flight, 1);
}

#[test]
fn a_failed_submodule_push_runs_nothing_more() {
    let mut fixture = fixture_with(true);
    fixture.stopped(RepoCommandKind::Push);

    let followups = fixture.answer(UnpushedSubmodulesAnswer::PushSubmodulesFirst);

    assert!(followups.is_empty(), "{followups:?}");
    assert!(fixture.pushes().is_empty());
    let repo = &fixture.state.repos[0];
    assert_eq!(repo.push_in_flight, 0);
    assert!(repo.feedback.last_error.is_some());
}

#[test]
fn a_git_flow_push_stopped_for_submodules_runs_again_past_the_check() {
    let mut fixture = fixture();
    fixture.stopped(RepoCommandKind::GitFlow(GitFlowCommandKind::RetryPush {
        finished_locally: None,
    }));

    let prompt = fixture.prompt();
    let effects = reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::AnswerUnpushedSubmodulesPrompt {
            prompt,
            answer: UnpushedSubmodulesAnswer::PushAnyway,
        },
    );

    assert!(
        matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::GitFlow(
                GitFlowRun {
                    repo_id: REPO,
                    command: GitFlowCommandKind::RetryPush { .. },
                    ..
                }
            ))]
        ),
        "{effects:?}"
    );
    assert_eq!(
        fixture.state.submodule_push_override,
        Some(SubmodulePushOverride {
            repo_id: REPO,
            push: RepoCommandKind::GitFlow(GitFlowCommandKind::RetryPush {
                finished_locally: None,
            }),
        })
    );
}

#[test]
fn push_anyway_that_starts_no_push_leaves_the_check_on() {
    let mut fixture = fixture();
    let stale = crate::msg::TagPushCommand {
        opening: crate::model::RepoLifetime::allocate(),
        request: gitcomet_core::tag_push::TagPushRequest {
            check_default_branch: false,
            previous_upstream: None,
            mode: gitcomet_core::tag_push::TagPushMode::FollowAnnotated,
            remote: "origin".into(),
            expected_destinations: None,
            branch: "topic".into(),
            local_branch: "topic".into(),
            head: head(),
            set_upstream: false,
        },
    };
    let prompt = fixture.stopped(RepoCommandKind::PushWithTags { push: stale });

    let effects = reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::AnswerUnpushedSubmodulesPrompt {
            prompt,
            answer: UnpushedSubmodulesAnswer::PushAnyway,
        },
    );

    assert!(effects.is_empty(), "the tab reopened since: {effects:?}");
    assert_eq!(fixture.state.submodule_push_override, None);
    fixture.run_msg(Msg::Push { repo_id: REPO });
    assert!(
        fixture.pushes().is_empty(),
        "the next push is still checked"
    );
}

#[test]
fn dismissing_or_closing_the_repository_drops_the_prompt_and_the_override() {
    let mut fixture = fixture();
    let prompt = fixture.stopped(RepoCommandKind::Push);
    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::DismissUnpushedSubmodulesPrompt { prompt },
    );
    assert_eq!(fixture.state.unpushed_submodules_prompt, None);

    fixture.stopped(RepoCommandKind::Push);
    fixture.state.submodule_push_override = Some(SubmodulePushOverride {
        repo_id: REPO,
        push: RepoCommandKind::Push,
    });
    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::CloseRepo { repo_id: REPO },
    );
    assert_eq!(fixture.state.unpushed_submodules_prompt, None);
    assert_eq!(fixture.state.submodule_push_override, None);
}
