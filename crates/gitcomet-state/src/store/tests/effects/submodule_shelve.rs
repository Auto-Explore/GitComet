//! "Shelve and commit": the commit's own step stashes the changes inside the
//! first-level submodules it leaves behind, and commits nothing if that fails.
//! Stashes inside a submodule wait for that submodule's own mutation gate.

use super::repository_operations::apply_effect_with_state_for_test;
use super::*;
use crate::model::{CommitRequest, SubmoduleShelve};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::services::{CommitOperationOutcome, PullFetchScope};
use gitcomet_core::test_support::git_fixture;

const REPO: RepoId = RepoId(9540);
const FIXTURE_CONFIG: &[(&str, &str)] = &[
    ("user.name", "Test"),
    ("user.email", "test@example.com"),
    ("commit.gpgsign", "false"),
    ("core.autocrlf", "false"),
    ("core.eol", "lf"),
];

fn git_out(repo: &Path, args: &[&str]) -> String {
    let output = git_fixture::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn init(repo: &Path, file: &str) {
    fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    git_fixture::append_config(repo, FIXTURE_CONFIG);
    fs::write(repo.join(file), "seed\n").unwrap();
    run_git(repo, &["add", file]);
    run_git(repo, &["commit", "-qm", "seed"]);
}

/// `parent` records `child` at `mods/child`; `child.txt` is edited inside it,
/// `notes.txt` is new there, and `parent.txt` is staged in the parent.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let (child, parent) = (root.join("child"), root.join("parent"));
    init(&child, "child.txt");
    init(&parent, "parent.txt");
    run_git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            child.to_str().unwrap(),
            "mods/child",
        ],
    );
    run_git(&parent, &["commit", "-qm", "add child"]);
    let checkout = parent.join("mods/child");
    git_fixture::append_submodule_config(&checkout, FIXTURE_CONFIG);
    fs::write(checkout.join("child.txt"), "edited\n").unwrap();
    fs::write(checkout.join("notes.txt"), "untracked\n").unwrap();
    fs::write(parent.join("parent.txt"), "staged\n").unwrap();
    run_git(&parent, &["add", "parent.txt"]);
    (dir, parent)
}

fn commit_shelving(parent: &Path, paths: Vec<PathBuf>) {
    run_effect(parent, shelving_commit(paths));
}

fn shelving_commit(paths: Vec<PathBuf>) -> Effect {
    Effect::Commit {
        repo_id: REPO,
        request: CommitRequest {
            message: "ship".into(),
            amend: false,
            push_after_commit: false,
            hooks: gitcomet_core::services::GitHooks::Run,
        },
        identity: None,
        auth: None,
        shelve: Some(SubmoduleShelve {
            paths,
            message: "Shelved while committing parent: ship".into(),
        }),
    }
}

fn run_effect(parent: &Path, effect: Effect) {
    run_effect_on(parent, |repo| repo, effect);
}

/// As `run_effect`, with the parent's repository wrapped by `wrap`.
fn run_effect_on(
    parent: &Path,
    wrap: impl FnOnce(Arc<dyn GitRepository>) -> Arc<dyn GitRepository>,
    effect: Effect,
) -> (RepositoryRuntimes, AppState) {
    let (backend, mut repos, mut state) = open_parent(parent, wrap);
    let executor = super::super::executor::TaskExecutor::new(1);
    apply_effect_with_state_for_test(&executor, &backend, &mut repos, &mut state, effect);
    executor.join();
    (repos, state)
}

/// The parent's tab, open, with its repository wrapped by `wrap`.
fn open_parent(
    parent: &Path,
    wrap: impl FnOnce(Arc<dyn GitRepository>) -> Arc<dyn GitRepository>,
) -> (Arc<dyn GitBackend>, RepositoryRuntimes, AppState) {
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let repo = wrap(backend.open(parent).unwrap());
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, repo.clone());
    let mut state = AppState::test_default();
    let mut repo_state = RepoState::new_opening(REPO, repo.spec().clone());
    repo_state.set_open(Loadable::Ready(()));
    state.repos.push(repo_state);
    state.active_repo = Some(REPO);
    (backend, repos, state)
}

#[test]
fn shelving_stashes_tracked_changes_in_the_submodule_then_commits() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");

    commit_shelving(&parent, vec![PathBuf::from("mods/child")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "ship");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "seed\n"
    );
    assert!(
        child.join("notes.txt").exists(),
        "untracked files stay, as the guard counted only tracked changes"
    );
    assert!(
        git_out(&child, &["stash", "list"]).contains("Shelved while committing parent: ship"),
        "the changes wait in the submodule's stash"
    );
}

#[test]
fn a_failed_shelve_commits_nothing() {
    let (_dir, parent) = fixture();

    commit_shelving(&parent, vec![PathBuf::from("mods/missing")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        git_out(&parent, &["diff", "--cached", "--name-only"]),
        "parent.txt",
        "the staged change stays staged"
    );
}

#[test]
fn a_commit_that_fails_gives_the_shelved_changes_back() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let hook = parent.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    gitcomet_core::test_support::script::write_executable(&hook, "#!/bin/sh\nexit 1\n");

    commit_shelving(&parent, vec![PathBuf::from("mods/child")]);

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
}

#[cfg(unix)]
fn cancel_shelving_commit_in_hook(parent: &Path, hook: &str) -> Error {
    use crate::msg::InternalMsg;
    use gitcomet_core::git_operation::{self, GitOperationEvent};
    gitcomet_core::test_support::script::install_hook(parent, hook, "#!/bin/sh\nsleep 5\n");
    let (backend, mut repos, state) = open_parent(parent, |repo| repo);
    let executor = super::super::executor::TaskExecutor::new(1);
    let (tx, rx) = std::sync::mpsc::channel();
    schedule_effect_with_state_for_test(
        &executor,
        &executor,
        &backend,
        &mut repos,
        state,
        tx,
        shelving_commit(vec!["mods/child".into()]),
    );
    let mut cancelled = false;
    for msg in rx {
        match msg {
            Msg::Internal(InternalMsg::GitOperationEvent {
                operation_id,
                event: GitOperationEvent::HookStarted { name, .. },
                ..
            }) if name == hook => {
                assert!(git_operation::cancel(operation_id));
                cancelled = true;
            }
            Msg::Internal(InternalMsg::GitOperationFinished {
                message,
                outer_outcome,
                ..
            }) => {
                executor.join();
                assert!(cancelled, "{hook} did not run");
                assert_eq!(
                    outer_outcome,
                    crate::model::GitOperationOuterOutcome::Cancelled
                );
                let InternalMsg::CommitFinished { result, .. } = *message else {
                    panic!("expected the commit result");
                };
                return result.unwrap_err();
            }
            _ => {}
        }
    }
    panic!("expected a commit interrupted during a hook");
}

#[cfg(unix)]
#[test]
fn cancelling_a_pre_commit_hook_restores_the_shelved_changes() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let error = cancel_shelving_commit_in_hook(&parent, "pre-commit");
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
}

#[cfg(unix)]
#[test]
fn cancelling_a_post_commit_hook_reports_the_new_head_and_keeps_the_shelf() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let error = cancel_shelving_commit_in_hook(&parent, "post-commit");
    let head = git_out(&parent, &["rev-parse", "HEAD"]);
    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "ship");
    assert!(
        matches!(error.kind(), ErrorKind::CommitHeadChanged { head: actual, .. } if actual.as_ref() == head)
    );
    assert!(error.to_string().contains(&head[..7]), "{error}");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "seed\n"
    );
    assert!(git_out(&child, &["stash", "list"]).contains("Shelved while committing"));
}

#[test]
fn a_later_failed_shelve_gives_the_earlier_ones_back() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");

    commit_shelving(
        &parent,
        vec![PathBuf::from("mods/child"), PathBuf::from("mods/missing")],
    );

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "add child");
    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
}

/// Runs `effect` while the test holds `child`'s mutation gate, as a stash
/// action in the submodule's own tab would; checks `waiting` before letting
/// it go.
fn run_holding_child_gate(parent: &Path, effect: Effect, waiting: impl FnOnce()) {
    let (backend, mut repos, state) = open_parent(parent, |repo| repo);
    let child = backend.open(&parent.join("mods/child")).unwrap();
    let gate = crate::store::mutation_gate::for_repo(child.as_ref());
    let held = gate.write().unwrap();
    let executor = super::super::executor::TaskExecutor::new(1);
    let (tx, rx) = std::sync::mpsc::channel();
    schedule_effect_with_state_for_test(
        &executor, &executor, &backend, &mut repos, state, tx, effect,
    );
    assert!(
        recv_effect_message(&rx, Duration::from_millis(300)).is_err(),
        "the effect finishes nothing while the gate is held"
    );
    waiting();
    drop(held);
    executor.join();
}

#[test]
fn shelving_waits_for_the_submodules_own_stash_actions() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let effect = Effect::Commit {
        repo_id: REPO,
        request: CommitRequest {
            message: "ship".into(),
            amend: false,
            push_after_commit: false,
            hooks: gitcomet_core::services::GitHooks::Run,
        },
        identity: None,
        auth: None,
        shelve: Some(SubmoduleShelve {
            paths: vec![PathBuf::from("mods/child")],
            message: "Shelved while committing parent: ship".into(),
        }),
    };

    run_holding_child_gate(&parent, effect, || {
        assert_eq!(git_out(&child, &["stash", "list"]), "", "still waiting");
    });

    assert_eq!(git_out(&parent, &["log", "-1", "--format=%s"]), "ship");
    assert_ne!(git_out(&child, &["stash", "list"]), "");
}

#[test]
fn a_discard_that_stashes_in_a_submodule_waits_for_its_stash_actions() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let recorded = git_out(&child, &["rev-parse", "HEAD"]);
    fs::write(child.join("moved.txt"), "moved\n").unwrap();
    run_git(&child, &["add", "moved.txt"]);
    run_git(&child, &["commit", "-qm", "move"]);
    let effect = Effect::DiscardWorktreeChangesPaths {
        repo_id: REPO,
        paths: vec![PathBuf::from("mods/child")],
        submodules: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy::KeepWorkAndCheckOut,
        target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
    };

    run_holding_child_gate(&parent, effect, || {
        assert_eq!(git_out(&child, &["stash", "list"]), "", "still waiting");
    });

    assert_eq!(git_out(&child, &["rev-parse", "HEAD"]), recorded);
    assert_ne!(git_out(&child, &["stash", "list"]), "");
}

/// The real parent, whose commit runs `before` and then fails asking for a
/// signing key's passphrase.
struct SignInFails {
    inner: Arc<dyn GitRepository>,
    before: Box<dyn Fn() + Send + Sync>,
}

impl GitRepository for SignInFails {
    fn spec(&self) -> &RepoSpec {
        self.inner.spec()
    }
    fn log_head_page(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.inner.log_head_page(limit, cursor, cancellation)
    }
    fn commit_details(&self, id: &CommitId) -> Result<CommitDetails> {
        self.inner.commit_details(id)
    }
    fn reflog_head(&self, limit: usize) -> Result<Vec<ReflogEntry>> {
        self.inner.reflog_head(limit)
    }
    fn current_branch(&self, cancellation: &CancellationToken) -> Result<String> {
        self.inner.current_branch(cancellation)
    }
    fn list_branches(&self, cancellation: &CancellationToken) -> Result<Vec<Branch>> {
        self.inner.list_branches(cancellation)
    }
    fn list_remotes(&self, cancellation: &CancellationToken) -> Result<Vec<Remote>> {
        self.inner.list_remotes(cancellation)
    }
    fn list_remote_branches(&self, cancellation: &CancellationToken) -> Result<Vec<RemoteBranch>> {
        self.inner.list_remote_branches(cancellation)
    }
    fn status(&self, cancellation: &CancellationToken) -> Result<RepoStatus> {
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
    fn stash_list(&self, cancellation: &CancellationToken) -> Result<Vec<StashEntry>> {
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
    fn commit_with_outcome(&self, message: &str) -> Result<CommitOperationOutcome> {
        self.inner.commit_with_outcome(message)
    }
    fn commit_with_hooks(
        &self,
        _message: &str,
        _identity: Option<&gitcomet_core::commit_identity::CommitIdentity>,
        _hooks: gitcomet_core::services::GitHooks,
    ) -> Result<CommitOperationOutcome> {
        (self.before)();
        Err(Error::new(ErrorKind::Backend(
            "error: could not read Passphrase for signing key".into(),
        )))
    }
    fn fetch_all(&self, prune: bool) -> Result<CommandOutput> {
        self.inner.fetch_all(prune)
    }
    fn pull(&self, mode: PullMode, scope: PullFetchScope) -> Result<CommandOutput> {
        self.inner.pull(mode, scope)
    }
    fn push_with_output(&self) -> Result<CommandOutput> {
        self.inner.push_with_output()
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
}

fn sign_in_fails(
    before: impl Fn() + Send + Sync + 'static,
) -> impl FnOnce(Arc<dyn GitRepository>) -> Arc<dyn GitRepository> {
    move |inner| {
        Arc::new(SignInFails {
            inner,
            before: Box::new(before),
        })
    }
}

fn errors(state: &AppState) -> Vec<String> {
    state.repos[0]
        .feedback
        .diagnostics
        .iter()
        .filter(|entry| entry.kind == DiagnosticKind::Error)
        .map(|entry| entry.message.clone())
        .collect()
}

#[test]
fn a_sign_in_failure_gives_the_shelved_changes_back_and_its_retry_shelves_again() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    let shelve = SubmoduleShelve {
        paths: vec![PathBuf::from("mods/child")],
        message: "Shelved while committing parent: ship".into(),
    };

    let (mut repos, mut state) = run_effect_on(
        &parent,
        sign_in_fails(|| {}),
        shelving_commit(shelve.paths.clone()),
    );

    assert_eq!(
        fs::read_to_string(child.join("child.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(git_out(&child, &["stash", "list"]), "");
    let generation = state
        .auth_prompt
        .as_ref()
        .expect("the sign-in prompt opens")
        .generation;
    let retry = reduce(
        &mut repos,
        &std::sync::atomic::AtomicU64::new(1),
        &mut state,
        Msg::SubmitAuthPrompt {
            generation,
            username: None,
            secret: "passphrase".into(),
        },
    );
    assert!(
        matches!(retry.as_slice(), [Effect::Commit { shelve: Some(retried), .. }] if *retried == shelve),
        "{retry:?}"
    );
}

#[test]
fn shelved_changes_that_cannot_go_back_say_so_beside_the_sign_in_prompt() {
    let (_dir, parent) = fixture();
    let child = parent.join("mods/child");
    // An edit made while the commit ran: the stash no longer applies.
    let blocking = child.join("child.txt");

    let (_repos, state) = run_effect_on(
        &parent,
        sign_in_fails(move || fs::write(&blocking, "meanwhile\n").unwrap()),
        shelving_commit(vec![PathBuf::from("mods/child")]),
    );

    assert!(
        state.auth_prompt.is_some(),
        "the sign-in prompt still opens"
    );
    assert_ne!(git_out(&child, &["stash", "list"]), "");
    let errors = errors(&state);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("mods/child") && error.contains("stash")),
        "{errors:?}"
    );
}
