//! A guarded submodule checkout from discard or update to prompt and back,
//! and submodules following their pointer after a checkout or reset.

use super::repository_operations::apply_effect_with_state_for_test;
use super::*;
use crate::model::{SubmoduleCheckoutOperation, SubmoduleCheckoutPrompt, SubmoduleSettings};
use crate::msg::InternalMsg;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::SubmodulePointer;
use gitcomet_core::services::ResetMode;
use gitcomet_core::submodule_checkout::{
    SubmoduleCheckoutBlocked, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport,
    SubmoduleCheckoutRisk, SubmoduleFollowReport, SubmodulePointerSnapshot,
};

const REPO: RepoId = RepoId(1);

fn child() -> PathBuf {
    PathBuf::from("mods/child")
}

fn recorded() -> CommitId {
    CommitId("a1b2c3d".repeat(6).into())
}

fn stash_entry() -> StashEntry {
    StashEntry {
        index: 0,
        id: CommitId("5".repeat(40).into()),
        message: "On main: wip".into(),
        created_at: None,
    }
}

fn risk() -> SubmoduleCheckoutRisk {
    SubmoduleCheckoutRisk {
        path: child(),
        checked_out: CommitId("b".repeat(40).into()),
        target: recorded(),
        has_inner_changes: true,
        unreferenced: false,
    }
}

/// A parent whose submodule `mods/child` has uncommitted changes: a guarded
/// checkout of it is refused, any other policy stashes them first. Records
/// each call that reaches Git.
struct SubmoduleCheckoutRepo {
    inner: DummyRepo,
    calls: Arc<Mutex<Vec<String>>>,
    snapshot_fails: bool,
    /// The discard's second submodule fails to check out.
    checkout_fails: bool,
    /// The linked worktree `open_worktree` hands out.
    linked: Option<Arc<dyn GitRepository>>,
}

impl SubmoduleCheckoutRepo {
    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn checkout(&self, policy: SubmoduleCheckoutPolicy) -> Result<SubmoduleCheckoutReport> {
        match policy {
            SubmoduleCheckoutPolicy::Guarded => Err(Error::new(
                ErrorKind::SubmoduleCheckoutBlocked(SubmoduleCheckoutBlocked(vec![risk()])),
            )),
            SubmoduleCheckoutPolicy::KeepWorkAndCheckOut => Ok(SubmoduleCheckoutReport {
                checked_out: vec![SubmodulePointer {
                    path: child(),
                    commit: recorded(),
                }],
                stashed: vec![child()],
                failed: if self.checkout_fails {
                    vec![(PathBuf::from("vendor/lib"), "untracked file".into())]
                } else {
                    Vec::new()
                },
                ..SubmoduleCheckoutReport::default()
            }),
            SubmoduleCheckoutPolicy::KeepCheckout => Ok(SubmoduleCheckoutReport::default()),
        }
    }
}

impl GitRepository for SubmoduleCheckoutRepo {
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
    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        Ok(())
    }
    fn create_branch_force_and_checkout(&self, name: &str, _target: &CommitId) -> Result<()> {
        self.record(format!("reset and checkout {name}"));
        Ok(())
    }
    fn merge_ref_with_output(
        &self,
        reference: &str,
        _options: &gitcomet_core::services::MergeOptions,
    ) -> Result<CommandOutput> {
        self.record(format!("merge {reference}"));
        Ok(CommandOutput::empty_success("git merge"))
    }
    fn stash_apply_on_new_branch(&self, name: &str, _commit: &CommitId) -> Result<()> {
        self.record(format!("stash branch {name}"));
        Ok(())
    }
    fn delete_branch(&self, name: &str) -> Result<()> {
        self.inner.delete_branch(name)
    }
    fn checkout_branch(&self, name: &str) -> Result<()> {
        self.record(format!("checkout {name}"));
        Ok(())
    }
    fn checkout_commit(&self, id: &CommitId) -> Result<()> {
        self.inner.checkout_commit(id)
    }
    fn stash_create(&self, message: &str, include_untracked: bool) -> Result<()> {
        self.inner.stash_create(message, include_untracked)
    }
    fn stash_list(
        &self,
        _cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        Ok(vec![stash_entry()])
    }
    fn stash_apply(&self, commit: &CommitId) -> Result<()> {
        self.inner.stash_apply(commit)
    }
    fn stash_drop(&self, _index: usize) -> Result<()> {
        Ok(())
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
        policy: SubmoduleCheckoutPolicy,
        target: gitcomet_core::submodule_checkout::DiscardTarget,
    ) -> Result<SubmoduleCheckoutReport> {
        let to_head = match target {
            gitcomet_core::submodule_checkout::DiscardTarget::Head => " to HEAD",
            gitcomet_core::submodule_checkout::DiscardTarget::Index => "",
        };
        self.record(format!("discard {} {policy:?}{to_head}", paths.len()));
        self.checkout(policy)
    }
    fn update_submodule_to_recorded(
        &self,
        path: &Path,
        policy: SubmoduleCheckoutPolicy,
    ) -> Result<SubmoduleCheckoutReport> {
        self.record(format!("update {} {policy:?}", path.display()));
        self.checkout(policy)
    }
    fn push_with_output(&self) -> Result<CommandOutput> {
        unreachable!("nothing here pushes")
    }
    fn reset_with_output(&self, target: &str, mode: ResetMode) -> Result<CommandOutput> {
        self.record(format!("reset {mode:?} {target}"));
        Ok(CommandOutput::empty_success("git reset"))
    }
    fn fast_forward_branch_with_output(
        &self,
        request: &gitcomet_core::branch_ops::FastForwardBranch,
    ) -> Result<CommandOutput> {
        self.record(format!("fast-forward {}", request.branch));
        Ok(CommandOutput::empty_success("git merge --ff-only"))
    }
    fn open_worktree(&self, _path: &Path) -> Result<Arc<dyn GitRepository>> {
        self.linked
            .clone()
            .ok_or_else(|| Error::new(ErrorKind::Backend("no linked worktree".into())))
    }
    fn submodule_pointer_snapshot(&self) -> Result<Option<SubmodulePointerSnapshot>> {
        self.record("snapshot".to_string());
        if self.snapshot_fails {
            return Err(Error::new(ErrorKind::Backend("index locked".into())));
        }
        Ok(Some(SubmodulePointerSnapshot {
            in_sync: vec![SubmodulePointer {
                path: child(),
                commit: CommitId("b".repeat(40).into()),
            }],
        }))
    }
    fn follow_submodule_pointers(
        &self,
        _snapshot: &SubmodulePointerSnapshot,
    ) -> Result<SubmoduleFollowReport> {
        self.record("follow".to_string());
        Ok(SubmoduleFollowReport {
            checked_out: vec![SubmodulePointer {
                path: child(),
                commit: recorded(),
            }],
            ..SubmoduleFollowReport::default()
        })
    }
}

struct Fixture {
    repos: RepositoryRuntimes,
    state: AppState,
    calls: Arc<Mutex<Vec<String>>>,
}

fn fixture() -> Fixture {
    fixture_with(false, false)
}

fn fixture_with(snapshot_fails: bool, checkout_fails: bool) -> Fixture {
    fixture_beside(snapshot_fails, checkout_fails, None)
}

/// A parent whose `open_worktree` hands out `linked`.
fn fixture_beside(
    snapshot_fails: bool,
    checkout_fails: bool,
    linked: Option<Arc<dyn GitRepository>>,
) -> Fixture {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(
        REPO,
        Arc::new(SubmoduleCheckoutRepo {
            inner: DummyRepo::new("/tmp/app"),
            calls: Arc::clone(&calls),
            snapshot_fails,
            checkout_fails,
            linked,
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
        calls,
    }
}

impl Fixture {
    /// Reduces `msg`, runs the effect that reaches Git, and reduces what
    /// comes back.
    fn run_msg(&mut self, msg: Msg) {
        self.run_msg_collecting_followups(msg);
    }

    /// As `run_msg`, returning the effects the replies ask for.
    fn run_msg_collecting_followups(&mut self, msg: Msg) -> Vec<Effect> {
        let effects = reduce(&mut self.repos, &AtomicU64::new(9800), &mut self.state, msg);
        let executor = super::super::executor::TaskExecutor::new(1);
        let backend: Arc<dyn GitBackend> = Arc::new(PanicOpenBackend);
        let mut followups = Vec::new();
        for effect in effects.into_iter().filter(|effect| {
            matches!(
                effect,
                Effect::DiscardWorktreeChangesPaths { .. }
                    | Effect::UpdateSubmoduleToRecorded { .. }
                    | Effect::CheckoutBranch { .. }
                    | Effect::CreateBranchAndCheckout { .. }
                    | Effect::StashBranch { .. }
                    | Effect::RepoCommand(_)
            )
        }) {
            followups.extend(apply_effect_with_state_for_test(
                &executor,
                &backend,
                &mut self.repos,
                &mut self.state,
                effect,
            ));
        }
        followups
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn prompt(&self) -> SubmoduleCheckoutPrompt {
        self.state
            .submodule_checkout_prompt
            .clone()
            .expect("the guard stopped the checkout")
    }

    fn notices(&self) -> Vec<String> {
        self.state
            .notifications
            .iter()
            .map(|notification| notification.message.clone())
            .collect()
    }

    fn repo(&self) -> &RepoState {
        &self.state.repos[0]
    }
}

fn discard_child_and_readme() -> Msg {
    Msg::DiscardWorktreeChangesPaths {
        repo_id: REPO,
        paths: vec![child(), PathBuf::from("README.md")],
        target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
    }
}

#[test]
fn a_guarded_discard_opens_the_prompt_instead_of_an_error() {
    let mut fixture = fixture();
    fixture.run_msg(discard_child_and_readme());

    assert_eq!(fixture.calls(), vec!["discard 2 Guarded"]);
    let prompt = fixture.prompt();
    assert_eq!(prompt.repo_id, REPO);
    assert_eq!(prompt.risks, vec![risk()]);
    assert_eq!(
        prompt.operation,
        SubmoduleCheckoutOperation::Discard {
            paths: vec![child(), PathBuf::from("README.md")],
            target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
        }
    );
    assert_eq!(fixture.repo().local_actions_in_flight, 0);
    assert_eq!(fixture.repo().feedback.last_error, None);
    assert!(fixture.notices().is_empty(), "the prompt replaces a notice");

    fixture.run_msg(discard_child_and_readme());
    assert_ne!(
        fixture.prompt().generation,
        prompt.generation,
        "each stop is a new prompt"
    );
}

#[test]
fn a_stopped_staged_list_discard_goes_to_head_when_answered() {
    let mut fixture = fixture();
    fixture.run_msg(Msg::DiscardWorktreeChangesPaths {
        repo_id: REPO,
        paths: vec![child()],
        target: gitcomet_core::submodule_checkout::DiscardTarget::Head,
    });
    assert_eq!(fixture.calls(), vec!["discard 1 Guarded to HEAD"]);

    let prompt = fixture.prompt();
    fixture.run_msg(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    });
    assert_eq!(
        fixture.calls(),
        vec!["discard 1 KeepWorkAndCheckOut to HEAD"]
    );
}

#[test]
fn keeping_the_work_runs_the_discard_again_and_says_what_moved() {
    let mut fixture = fixture();
    fixture.run_msg(discard_child_and_readme());
    fixture.calls();

    let prompt = fixture.prompt();
    fixture.run_msg(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    });
    assert_eq!(fixture.calls(), vec!["discard 2 KeepWorkAndCheckOut"]);
    assert!(fixture.state.submodule_checkout_prompt.is_none());
    assert_eq!(
        fixture.notices(),
        vec!["Stashed the changes in child first. Checked out child at a1b2c3d".to_string()]
    );
    assert_eq!(fixture.repo().local_actions_in_flight, 0);
}

#[test]
fn a_failed_submodule_fails_the_discard_after_saying_what_the_others_did() {
    let mut fixture = fixture_with(false, true);
    fixture.run_msg(discard_child_and_readme());
    fixture.calls();
    let prompt = fixture.prompt();
    fixture.run_msg(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    });
    assert_eq!(
        fixture.notices().first().map(String::as_str),
        Some("Stashed the changes in child first. Checked out child at a1b2c3d")
    );
    assert_eq!(
        fixture.repo().feedback.last_error.as_deref(),
        Some("Could not check out vendor/lib: untracked file")
    );
    assert_eq!(fixture.repo().local_actions_in_flight, 0);
}

#[test]
fn keeping_the_checkout_discards_in_the_parent_only() {
    let mut fixture = fixture();
    fixture.run_msg(discard_child_and_readme());
    fixture.calls();
    let prompt = fixture.prompt();
    fixture.run_msg(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepCheckout,
    });
    assert_eq!(fixture.calls(), vec!["discard 2 KeepCheckout"]);
    assert!(fixture.notices().is_empty());
}

#[test]
fn a_dismissed_prompt_runs_nothing_and_a_closed_tab_forgets_it() {
    let mut fixture = fixture();
    fixture.run_msg(discard_child_and_readme());
    fixture.calls();
    let prompt = fixture.prompt();
    fixture.run_msg(Msg::DismissSubmoduleCheckoutPrompt { prompt });
    assert!(fixture.state.submodule_checkout_prompt.is_none());
    assert!(fixture.calls().is_empty());

    fixture.run_msg(discard_child_and_readme());
    assert!(fixture.state.submodule_checkout_prompt.is_some());
    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::CloseRepo { repo_id: REPO },
    );
    assert!(fixture.state.submodule_checkout_prompt.is_none());
}

#[test]
fn updating_to_the_recorded_commit_is_guarded_the_same_way() {
    let mut fixture = fixture();
    fixture.run_msg(Msg::UpdateSubmoduleToRecorded {
        repo_id: REPO,
        path: child(),
    });
    assert_eq!(fixture.calls(), vec!["update mods/child Guarded"]);
    let prompt = fixture.prompt();
    assert_eq!(
        prompt.operation,
        SubmoduleCheckoutOperation::UpdateToRecorded { path: child() }
    );

    fixture.run_msg(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    });
    assert_eq!(
        fixture.calls(),
        vec!["update mods/child KeepWorkAndCheckOut"]
    );
    assert_eq!(fixture.repo().local_actions_in_flight, 0);
}

#[test]
fn a_checkout_moves_in_sync_submodules_unless_the_setting_is_off() {
    let mut fixture = fixture();
    fixture.run_msg(Msg::CheckoutBranch {
        repo_id: REPO,
        name: "side".into(),
    });
    assert_eq!(fixture.calls(), vec!["snapshot", "checkout side", "follow"]);
    assert_eq!(
        fixture.notices().last().map(String::as_str),
        Some("Checked out child at a1b2c3d")
    );

    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::SetSubmoduleSettings(SubmoduleSettings {
            follow_pointers: false,
        }),
    );
    fixture.run_msg(Msg::CheckoutBranch {
        repo_id: REPO,
        name: "main".into(),
    });
    assert_eq!(fixture.calls(), vec!["checkout main"]);
}

#[test]
fn branching_merging_and_stash_branches_move_in_sync_submodules() {
    let mut fixture = fixture();
    let target = "a".repeat(40);
    fixture.run_msg(Msg::CreateBranchAndCheckout {
        repo_id: REPO,
        name: "topic".into(),
        target: target.clone(),
        force: false,
    });
    assert_eq!(
        fixture.calls(),
        vec!["snapshot", "checkout topic", "follow"]
    );
    fixture.run_msg(Msg::CreateBranchAndCheckout {
        repo_id: REPO,
        name: "topic".into(),
        target,
        force: true,
    });
    assert_eq!(
        fixture.calls(),
        vec!["snapshot", "reset and checkout topic", "follow"]
    );
    fixture.run_msg(Msg::MergeRef {
        repo_id: REPO,
        reference: "side".into(),
        fast_forward: gitcomet_core::services::MergeFastForward::Allow,
    });
    assert_eq!(fixture.calls(), vec!["snapshot", "merge side", "follow"]);
    let stash = crate::model::StashTarget::at(&[stash_entry()], 0).unwrap();
    fixture.run_msg(Msg::StashBranch {
        repo_id: REPO,
        name: "fix".into(),
        stash,
    });
    assert_eq!(
        fixture.calls(),
        vec!["snapshot", "stash branch fix", "follow"]
    );
}

#[test]
fn only_a_hard_reset_moves_submodules() {
    let mut fixture = fixture();
    for (mode, expected) in [
        (ResetMode::Soft, vec!["reset Soft HEAD~1"]),
        (ResetMode::Mixed, vec!["reset Mixed HEAD~1"]),
        (
            ResetMode::Hard,
            vec!["snapshot", "reset Hard HEAD~1", "follow"],
        ),
    ] {
        fixture.run_msg(Msg::Reset {
            repo_id: REPO,
            target: "HEAD~1".into(),
            mode,
        });
        assert_eq!(fixture.calls(), expected, "{mode:?}");
    }
}

#[test]
fn followed_pointers_that_stay_or_fail_are_reported() {
    let mut fixture = fixture();
    let pointer = |path: &str| SubmodulePointer {
        path: PathBuf::from(path),
        commit: recorded(),
    };
    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::Internal(InternalMsg::SubmodulePointersFollowed {
            repo_id: REPO,
            report: SubmoduleFollowReport {
                checked_out: vec![pointer("a"), pointer("libs/b")],
                left_with_changes: vec![pointer("vendor/c")],
                awaiting_approval: vec![pointer("vendor/e")],
                failed: vec![(pointer("d"), "not our ref".into())],
            },
        }),
    );
    assert_eq!(
        fixture.notices(),
        vec![
            "Checked out submodules a at a1b2c3d, b at a1b2c3d".to_string(),
            "c has uncommitted changes, so it stays where it is instead of moving to a1b2c3d"
                .to_string(),
            "e stays where it is: a1b2c3d comes from a local folder you have not approved. Use Update submodules to review it"
                .to_string(),
            "Could not check out d at a1b2c3d: not our ref".to_string(),
        ]
    );
}

#[test]
fn a_snapshot_that_cannot_be_read_is_reported_and_the_checkout_still_runs() {
    let mut fixture = fixture_with(true, false);
    fixture.run_msg(Msg::CheckoutBranch {
        repo_id: REPO,
        name: "side".into(),
    });
    assert_eq!(fixture.calls(), vec!["snapshot", "checkout side"]);
    let diagnostics = &fixture.repo().feedback.diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].message,
        "Could not read the submodules, so none follow: index locked"
    );
}

#[test]
fn a_moved_checkout_reloads_the_listed_submodules() {
    let mut fixture = fixture();
    fixture.state.repos[0].set_sidebar_data_request(crate::model::SidebarDataRequest {
        submodules: true,
        ..crate::model::SidebarDataRequest::default()
    });
    fixture.state.repos[0].set_submodules(Loadable::Ready(Vec::new()));
    fixture.run_msg(discard_child_and_readme());
    let prompt = fixture.prompt();

    let followups = fixture.run_msg_collecting_followups(Msg::AnswerSubmoduleCheckoutPrompt {
        prompt,
        policy: SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
    });
    // The action's finish cancels the loads issued before it, so the list
    // must be asked for again after the last cancellation.
    let last_cancel = followups
        .iter()
        .rposition(|effect| {
            matches!(
                effect,
                Effect::Control(crate::msg::ControlEffect::CancelRepoLoads { .. })
            )
        })
        .unwrap_or(0);
    assert!(
        followups[last_cancel..]
            .iter()
            .any(|effect| matches!(effect, Effect::LoadSubmodules { repo_id: REPO })),
        "{followups:?}"
    );
}

#[test]
fn a_linked_fast_forward_moves_that_checkouts_submodules_unless_the_setting_is_off() {
    let linked = PathBuf::from("/tmp/app-linked");
    let linked_calls = Arc::new(Mutex::new(Vec::new()));
    let mut fixture = fixture_beside(
        false,
        false,
        Some(Arc::new(SubmoduleCheckoutRepo {
            inner: DummyRepo::new("/tmp/app-linked"),
            calls: Arc::clone(&linked_calls),
            snapshot_fails: false,
            checkout_fails: false,
            linked: None,
        })),
    );
    let fast_forward = || Msg::BranchOp {
        repo_id: REPO,
        op: crate::msg::BranchOp::FastForward(gitcomet_core::branch_ops::FastForwardBranch {
            branch: "topic".into(),
            expected_tip: CommitId("b".repeat(40).into()),
            expected_worktree: Some(linked.clone()),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "topic".into(),
            },
            fetch: false,
        }),
    };

    fixture.run_msg(fast_forward());

    assert_eq!(fixture.calls(), vec!["fast-forward topic"]);
    assert_eq!(*linked_calls.lock().unwrap(), vec!["snapshot", "follow"]);
    assert_eq!(
        fixture.notices().last().map(String::as_str),
        Some("Checked out child at a1b2c3d")
    );

    linked_calls.lock().unwrap().clear();
    reduce(
        &mut fixture.repos,
        &AtomicU64::new(1),
        &mut fixture.state,
        Msg::SetSubmoduleSettings(SubmoduleSettings {
            follow_pointers: false,
        }),
    );
    fixture.run_msg(fast_forward());

    assert_eq!(fixture.calls(), vec!["fast-forward topic"]);
    assert!(linked_calls.lock().unwrap().is_empty());
}
