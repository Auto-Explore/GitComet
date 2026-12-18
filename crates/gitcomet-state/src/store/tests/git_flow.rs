use crate::model::{AppState, Loadable, RepoId, RepoState};
use crate::msg::{
    ChangedPaths, Effect, GitFlowCommandKind, GitFlowEffect, GitFlowInternalMsg, GitFlowMsg,
    GitFlowRun, InternalMsg, Msg, RepoCommandEffect, RepoCommandKind, RepoExternalChange,
};
use crate::store::executor::TaskExecutor;
use crate::store::reduce;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::tests::effects::schedule_effect_with_state_for_test;
use gitcomet_core::domain::{
    Branch, CommitDetails, CommitId, DiffTarget, LogCursor, LogPage, ReflogEntry, Remote,
    RemoteBranch, RepoSpec, RepoStatus, RepositoryRequirement, StashEntry,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::{
    CancellationToken, CommandOutput, CommitOperationOutcome, GitBackend, GitRepository,
    PullFetchScope, PullMode,
};
use gitcomet_core::test_support::git_fixture::git_command;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

const REPO: RepoId = RepoId(1);

fn open_state() -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/repo".into(),
        },
    ));
    state.repos[0].set_open(Loadable::Ready(()));
    state.repos[0].set_head_branch(Loadable::Ready("main".into()));
    state.active_repo = Some(REPO);
    state
}

fn loads(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::GitFlow(GitFlowEffect::Load { repo_id: REPO })
            )
        })
        .count()
}

fn loaded(result: Result<GitFlowSnapshot, Error>) -> Msg {
    Msg::Internal(InternalMsg::GitFlow(GitFlowInternalMsg::Loaded {
        repo_id: REPO,
        result: result.map(Box::new),
    }))
}

fn avh_snapshot() -> GitFlowSnapshot {
    GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config: vec![ConfigEntry::new("gitflow.branch.master", Some("main"))],
        ..GitFlowInputs::default()
    })
}

fn worktree_paths(paths: &[&str]) -> RepoExternalChange {
    RepoExternalChange {
        paths: ChangedPaths::known(paths.iter().map(PathBuf::from).collect()),
        ..RepoExternalChange::worktree()
    }
}

#[test]
fn external_changes_to_config_state_or_the_shared_file_reload_git_flow() {
    let cases = [
        (
            "config",
            RepoExternalChange {
                verification_context: true,
                ..Default::default()
            },
            1,
        ),
        ("git directory", RepoExternalChange::GitState, 1),
        (
            "shared file",
            worktree_paths(&[".gitflow", "src/lib.rs"]),
            1,
        ),
        ("unattributed worktree", RepoExternalChange::Worktree, 1),
        (
            "other worktree files",
            worktree_paths(&["src/lib.rs", "sub/.gitflow"]),
            0,
        ),
        ("index", RepoExternalChange::Index, 0),
    ];
    for (name, change, expected) in cases {
        let mut state = open_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let changed = || Msg::RepoExternallyChanged {
            repo_id: REPO,
            change: change.clone(),
        };
        assert_eq!(
            loads(&reduce(&mut repos, &ids, &mut state, changed())),
            expected,
            "{name}"
        );
        if expected == 0 {
            continue;
        }
        assert_eq!(
            loads(&reduce(&mut repos, &ids, &mut state, changed())),
            0,
            "{name}: coalesced while loading"
        );
        let finished = reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
        assert_eq!(loads(&finished), 1, "{name}: the queued change replays");
        let finished = reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
        assert_eq!(loads(&finished), 0, "{name}: nothing left queued");
    }
}

#[test]
fn returning_to_a_worktree_restarts_its_cancelled_git_flow_load() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(3);
    let other = RepoId(2);
    let mut tab = RepoState::new_opening(
        other,
        RepoSpec {
            workdir: "/tmp/other".into(),
        },
    );
    tab.set_open(Loadable::Ready(()));
    state.repos.push(tab);
    let mut run = |msg| reduce(&mut repos, &ids, &mut state, msg);
    // Both the first read and a refresh of an existing snapshot can be cancelled.
    for _ in 0..2 {
        assert_eq!(loads(&run(Msg::ReloadRepo { repo_id: REPO })), 1);
        run(Msg::SetActiveRepo { repo_id: other });
        assert_eq!(loads(&run(Msg::SetActiveRepo { repo_id: REPO })), 1);
        assert_eq!(loads(&run(loaded(Ok(avh_snapshot())))), 0);
    }
    run(Msg::SetActiveRepo { repo_id: other });
    assert_eq!(loads(&run(Msg::SetActiveRepo { repo_id: REPO })), 0);
}

#[test]
fn reload_and_open_request_git_flow() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::ReloadRepo { repo_id: REPO },
    );
    assert_eq!(loads(&effects), 1);

    let mut state = open_state();
    let spec = state.repos[0].spec.clone();
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(InternalMsg::RepoOpenedOk {
            repository_mode: gitcomet_core::domain::RepositoryMode::WorkingTree,
            head_commit: None,
            preferences: None,
            repo_id: REPO,
            spec,
            repo: std::sync::Arc::new(gitcomet_core::test_support::UnconfiguredRepository::new(
                "/tmp/repo",
            )),
        }),
    );
    assert_eq!(loads(&effects), 1);
}

#[test]
fn a_loaded_snapshot_is_kept_through_later_failures() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::ReloadRepo { repo_id: REPO },
    );
    let rev = state.repos[0].git_flow_rev;

    reduce(&mut repos, &ids, &mut state, loaded(Ok(avh_snapshot())));
    let repo = &state.repos[0];
    assert_eq!(repo.git_flow_rev, rev + 1);
    let Loadable::Ready(snapshot) = &repo.git_flow else {
        panic!("expected a snapshot, got {:?}", repo.git_flow);
    };
    assert!(snapshot.config.is_some());

    for error in [
        ErrorKind::Cancelled,
        ErrorKind::Backend("config locked".into()),
    ] {
        reduce(&mut repos, &ids, &mut state, loaded(Err(Error::new(error))));
        assert_eq!(state.repos[0].git_flow_rev, rev + 1);
        assert!(matches!(state.repos[0].git_flow, Loadable::Ready(_)));
    }
}

#[test]
fn a_first_load_failure_is_recorded_without_a_banner() {
    let mut state = open_state();
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    reduce(
        &mut repos,
        &ids,
        &mut state,
        loaded(Err(Error::new(ErrorKind::Backend("config locked".into())))),
    );
    let repo = &state.repos[0];
    assert!(
        matches!(&repo.git_flow, Loadable::Error(message) if message.contains("config locked"))
    );
    assert_eq!(repo.feedback.last_error, None);
}

fn save_settings(config: FlowConfig) -> Msg {
    Msg::GitFlow(GitFlowMsg::SaveSettings {
        repo_id: REPO,
        config,
    })
}

fn save_settings_kind(config: FlowConfig) -> RepoCommandKind {
    RepoCommandKind::GitFlow(GitFlowCommandKind::SaveSettings { config })
}

#[test]
fn save_settings_runs_one_command_without_clearing_head_caches() {
    let mut state = open_state();
    state.repos[0]
        .head_gitlink_paths
        .insert(PathBuf::from("vendor/lib"));
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let config = FlowPreset::Classic.config("main");

    let message = save_settings(config.clone());
    assert!(message.class().requires_git);
    assert_eq!(
        message.repository_requirement(),
        Some((REPO, RepositoryRequirement::WorkingTree))
    );
    let effects = reduce(&mut repos, &ids, &mut state, message);

    assert!(
        matches!(
            effects.as_slice(),
            [Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
                repo_id: REPO,
                command: GitFlowCommandKind::SaveSettings { config: sent },
                auth: None,
            }))] if *sent == config
        ),
        "{effects:?}"
    );
    let repo = &state.repos[0];
    assert_eq!(repo.local_actions_in_flight, 1);
    assert_eq!(repo.head_gitlink_paths.len(), 1);
}

#[test]
fn a_finished_git_flow_command_releases_its_count_and_reloads_the_snapshot() {
    for result in [
        Ok(CommandOutput::empty_success("git flow init")),
        Err(Error::new(ErrorKind::Backend("config locked".into()))),
    ] {
        let succeeded = result.is_ok();
        let mut state = open_state();
        let mut repos = RepositoryRuntimes::default();
        let ids = AtomicU64::new(2);
        let config = FlowPreset::GitHubFlow.config("main");
        reduce(&mut repos, &ids, &mut state, save_settings(config.clone()));

        let effects = reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(save_settings_kind(config).finished(REPO, result)),
        );

        let repo = &state.repos[0];
        assert_eq!(repo.local_actions_in_flight, 0);
        assert_eq!(loads(&effects), 1, "succeeded: {succeeded}");
        let entry = repo.feedback.command_log.last().expect("logged");
        if succeeded {
            assert_eq!(entry.summary, "Git Flow settings: Saved");
        } else {
            assert!(
                entry.summary.contains("Git Flow settings"),
                "{}",
                entry.summary
            );
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = git_command().current_dir(repo).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

#[test]
fn the_save_settings_command_writes_the_settings_through_the_backend() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    git(
        workdir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let mut state = open_state();
    state.repos[0].set_spec(handle.spec().clone());
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, handle);
    let executor = TaskExecutor::new(1);
    let (sender, receiver) = std::sync::mpsc::channel();

    schedule_effect_with_state_for_test(
        &executor,
        &executor,
        &backend,
        &mut repos,
        state,
        sender,
        Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
            repo_id: REPO,
            command: GitFlowCommandKind::SaveSettings {
                config: FlowPreset::Classic.config("main"),
            },
            auth: None,
        })),
    );
    executor.join();

    let result = receiver
        .try_iter()
        .find_map(|message| match message {
            Msg::Internal(InternalMsg::GitOperationFinished { message, .. }) => match *message {
                InternalMsg::RepoCommandFinished { result, .. } => Some(result),
                _ => None,
            },
            _ => None,
        })
        .expect("the command finished");
    result.unwrap();
    assert_eq!(
        git(workdir, &["config", "gitflow.branch.develop.parent"]),
        "main"
    );
    assert_eq!(
        git(workdir, &["rev-parse", "develop"]),
        git(workdir, &["rev-parse", "main"])
    );
}

/// `git config --get`, `None` when the key is unset.
fn config_value(repo: &Path, key: &str) -> Option<String> {
    let output = git_command()
        .current_dir(repo)
        .args(["config", "--get", key])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[test]
fn rename_and_delete_branch_move_and_clear_git_flow_keys() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    git(workdir, &["init", "-q", "-b", "main"]);
    git(
        workdir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    for branch in [
        "feature/x",
        "feature/y",
        "feature/w",
        "feature/v",
        "feature/t",
    ] {
        git(workdir, &["branch", branch]);
        git(
            workdir,
            &["config", &format!("gitflow.branch.{branch}.base"), "main"],
        );
        git(
            workdir,
            &[
                "config",
                &format!("gitflow.worktree.{branch}.managed"),
                "true",
            ],
        );
    }
    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let handle = backend.open(workdir).unwrap();
    let mut state = open_state();
    state.repos[0].set_spec(handle.spec().clone());
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, handle);
    let (sender, _receiver) = std::sync::mpsc::channel();

    for effect in [
        Effect::RenameBranch {
            repo_id: REPO,
            old_name: "feature/x".to_owned(),
            new_name: "feature/z".to_owned(),
            force: false,
        },
        Effect::DeleteBranch {
            repo_id: REPO,
            name: "feature/y".to_owned(),
            force: false,
        },
        Effect::DeleteBranches {
            repo_id: REPO,
            names: vec!["feature/w".to_owned()],
            force: true,
        },
        Effect::RenameBranch {
            repo_id: REPO,
            old_name: "feature/v".to_owned(),
            new_name: "feature/u".to_owned(),
            force: true,
        },
        Effect::DeleteBranch {
            repo_id: REPO,
            name: "feature/t".to_owned(),
            force: true,
        },
    ] {
        let executor = TaskExecutor::new(1);
        schedule_effect_with_state_for_test(
            &executor,
            &executor,
            &backend,
            &mut repos,
            state.clone(),
            sender.clone(),
            effect,
        );
        executor.join();
    }

    let key = |name: &str| config_value(workdir, &format!("gitflow.{name}"));
    for renamed in ["feature/z", "feature/u"] {
        assert_eq!(
            key(&format!("branch.{renamed}.base")).as_deref(),
            Some("main")
        );
        assert_eq!(
            key(&format!("worktree.{renamed}.managed")).as_deref(),
            Some("true")
        );
    }
    for gone in [
        "feature/x",
        "feature/y",
        "feature/w",
        "feature/v",
        "feature/t",
    ] {
        assert_eq!(key(&format!("branch.{gone}.base")), None, "{gone}");
        assert_eq!(key(&format!("worktree.{gone}.managed")), None, "{gone}");
    }
}

/// Each call the user stops part-way: a change stops the operation and
/// succeeds, so the read after it shows whether it got the operation's
/// token; a read stops the operation and notes whether its own token saw it.
struct StoppedOperationRepo {
    spec: RepoSpec,
    /// Where `feature/y` is checked out, when in another worktree.
    other_worktree: Option<PathBuf>,
    reads_saw_stop: Arc<std::sync::Mutex<Vec<bool>>>,
}

impl StoppedOperationRepo {
    fn new(workdir: &str, reads_saw_stop: &Arc<std::sync::Mutex<Vec<bool>>>) -> Self {
        Self {
            spec: RepoSpec {
                workdir: workdir.into(),
            },
            other_worktree: None,
            reads_saw_stop: Arc::clone(reads_saw_stop),
        }
    }

    fn stop_operation(&self) -> gitcomet_core::services::Result<()> {
        gitcomet_core::git_operation::current()
            .expect("actions run inside their operation")
            .cancellation()
            .cancel();
        Ok(())
    }

    fn read(&self, cancellation: &CancellationToken) {
        self.reads_saw_stop
            .lock()
            .unwrap()
            .push(cancellation.is_cancelled());
    }
}

/// Opens every worktree as the one fake.
struct OneWorktreeBackend(Arc<dyn GitRepository>);

impl GitBackend for OneWorktreeBackend {
    fn open(&self, _workdir: &Path) -> gitcomet_core::services::Result<Arc<dyn GitRepository>> {
        Ok(Arc::clone(&self.0))
    }
}

fn unused<T>() -> gitcomet_core::services::Result<T> {
    Err(Error::new(ErrorKind::Unsupported("not used by this test")))
}

impl GitRepository for StoppedOperationRepo {
    fn acquire_git_flow_lease(
        &self,
    ) -> gitcomet_core::services::Result<gitcomet_core::services::RepositoryOperationLease> {
        self.stop_operation()?;
        Ok(gitcomet_core::services::RepositoryOperationLease::new(()))
    }
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }
    fn git_flow_inputs(
        &self,
        cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<GitFlowInputs> {
        self.read(cancellation);
        Ok(GitFlowInputs::default())
    }
    fn rename_branch(
        &self,
        _old_name: &str,
        _new_name: &str,
    ) -> gitcomet_core::services::Result<()> {
        self.stop_operation()
    }
    fn rename_branch_force(
        &self,
        _old_name: &str,
        _new_name: &str,
    ) -> gitcomet_core::services::Result<()> {
        self.stop_operation()
    }
    fn delete_branch(&self, _name: &str) -> gitcomet_core::services::Result<()> {
        self.stop_operation()
    }
    fn delete_branch_force(&self, _name: &str) -> gitcomet_core::services::Result<()> {
        self.stop_operation()
    }
    fn branch_checked_out_in_other_worktree(
        &self,
        name: &str,
    ) -> gitcomet_core::services::Result<Option<PathBuf>> {
        Ok(self.other_worktree.clone().filter(|_| name == "feature/y"))
    }
    fn worktree_status(
        &self,
        cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<gitcomet_core::domain::FileStatus>> {
        self.stop_operation()?;
        self.read(cancellation);
        Ok(Vec::new())
    }
    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Arc<LogPage>> {
        unused()
    }
    fn commit_details(&self, _id: &CommitId) -> gitcomet_core::services::Result<CommitDetails> {
        unused()
    }
    fn reflog_head(&self, _limit: usize) -> gitcomet_core::services::Result<Vec<ReflogEntry>> {
        unused()
    }
    fn current_branch(
        &self,
        cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<String> {
        self.stop_operation()?;
        self.read(cancellation);
        Ok("feature/y".to_owned())
    }
    fn list_branches(
        &self,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<Branch>> {
        unused()
    }
    fn list_remotes(
        &self,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<Remote>> {
        unused()
    }
    fn list_remote_branches(
        &self,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<RemoteBranch>> {
        unused()
    }
    fn status(
        &self,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<RepoStatus> {
        unused()
    }
    fn diff_unified(&self, _target: &DiffTarget) -> gitcomet_core::services::Result<String> {
        unused()
    }
    fn create_branch(
        &self,
        _name: &str,
        _target: &CommitId,
    ) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn checkout_branch(&self, _name: &str) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn checkout_commit(&self, _id: &CommitId) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn stash_create(
        &self,
        _message: &str,
        _include_untracked: bool,
    ) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn stash_list(
        &self,
        _cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Vec<StashEntry>> {
        unused()
    }
    fn stash_apply(&self, _commit: &CommitId) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn stash_drop(&self, _index: usize) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn stage(&self, _paths: &[&Path]) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn unstage(&self, _paths: &[&Path]) -> gitcomet_core::services::Result<()> {
        unused()
    }
    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> gitcomet_core::services::Result<CommitOperationOutcome> {
        unused()
    }
    fn fetch_all(&self, _prune: bool) -> gitcomet_core::services::Result<CommandOutput> {
        unused()
    }
    fn pull(
        &self,
        _mode: PullMode,
        _scope: PullFetchScope,
    ) -> gitcomet_core::services::Result<CommandOutput> {
        unused()
    }
    fn push_with_output(&self) -> gitcomet_core::services::Result<CommandOutput> {
        unused()
    }
    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
        _remote_url_policy: gitcomet_core::remote_url::RemoteUrlPolicy,
    ) -> gitcomet_core::services::Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport>
    {
        unused()
    }
}

/// A Stop reaches the Git Flow key updates after Rename and Delete branch,
/// the check of the other worktree a forced rename runs in, and the stage
/// guard's status read.
#[test]
fn branch_stage_and_flow_actions_read_under_the_operation_token() {
    let reads_saw_stop = Arc::new(std::sync::Mutex::new(Vec::new()));
    let repo: Arc<dyn GitRepository> = Arc::new(StoppedOperationRepo {
        other_worktree: Some("/tmp/other".into()),
        ..StoppedOperationRepo::new("/tmp/repo", &reads_saw_stop)
    });
    let other: Arc<dyn GitRepository> =
        Arc::new(StoppedOperationRepo::new("/tmp/other", &reads_saw_stop));
    let backend: Arc<dyn GitBackend> = Arc::new(OneWorktreeBackend(other));
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, repo);
    let (sender, _receiver) = std::sync::mpsc::channel();
    let rename = |force| Effect::RenameBranch {
        repo_id: REPO,
        old_name: "feature/x".to_owned(),
        new_name: "feature/y".to_owned(),
        force,
    };
    let delete = |force| Effect::DeleteBranch {
        repo_id: REPO,
        name: "feature/x".to_owned(),
        force,
    };
    let batch = Effect::DeleteBranches {
        repo_id: REPO,
        names: vec!["feature/x".to_owned()],
        force: false,
    };
    let stage = Effect::Stage {
        repo_id: REPO,
        request: crate::msg::StageRequest {
            guard: Some(crate::msg::StageGuard::CurrentStatus),
            ..crate::msg::StageRequest::path("a.txt".into())
        },
    };

    for effect in [
        rename(false),
        rename(true),
        delete(false),
        delete(true),
        batch,
        stage,
        Effect::RepoCommand(RepoCommandEffect::GitFlow(GitFlowRun {
            repo_id: REPO,
            command: GitFlowCommandKind::Abort,
            auth: None,
        })),
    ] {
        let executor = TaskExecutor::new(1);
        schedule_effect_with_state_for_test(
            &executor,
            &executor,
            &backend,
            &mut repos,
            open_state(),
            sender.clone(),
            effect,
        );
        executor.join();
    }

    assert_eq!(*reads_saw_stop.lock().unwrap(), [true; 8]);
}
