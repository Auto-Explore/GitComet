//! Finishing Git Flow branches end to end: merge methods, tags and updates,
//! conflicts with Continue and Abort, a run cut off after each step, other
//! tools' paused finishes, and the one push.

use crate::git_cli::{git_output, git_stdout, run_git};
use gitcomet_core::domain::{
    Branch, CommitDetails, CommitId, DiffTarget, LogCursor, LogPage, ReflogEntry, Remote,
    RemoteBranch, RepoSpec, RepoStatus, StashEntry, Tag, UpstreamDivergence, Worktree,
};
use gitcomet_core::error::{ErrorKind, GitFailureId};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{GitOperation, gather};
use gitcomet_core::git_flow::finish::{FinishOptions, MergeMethod, finish_plan};
use gitcomet_core::git_flow::inputs::ConfigScope;
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowOptions, FlowPlan, WorktreeCleanup};
use gitcomet_core::git_flow::record::{FlowOperationRecord, FlowPause, PausedOperation};
use gitcomet_core::git_flow::run::{
    FlowOutcome, FlowRefusal, PAUSED_AT_CONFLICTS, abort_operation, continue_operation,
    discard_unreadable_record, execute,
};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::services::{
    BranchUpdate, CancellationToken, CommandOutput, CommitOperationOutcome, GitBackend, GitHooks,
    GitRepository, MergeOptions, PullFetchScope, PullMode, RemoteRefUpdate,
    RepositoryOperationLease, ResetMode, Result, SequencerState, TagKind,
};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// A classic Git Flow clone of a bare `origin`, with `main` and `develop`
/// published and tracking, and `v` as the version tag prefix.
pub(crate) struct Fixture {
    dir: tempfile::TempDir,
    pub(crate) repo: PathBuf,
    pub(crate) remote: PathBuf,
}

pub(crate) fn fixture() -> Fixture {
    // Creating the same two repositories, configuring Git Flow and pushing
    // both branches for every test costs hundreds of Git processes on Windows.
    // Share only the initial bytes. Each test owns its worktree and bare remote.
    static INITIAL: OnceLock<FixtureTemplate> = OnceLock::new();
    INITIAL
        .get_or_init(|| create_fixture().template())
        .instantiate()
}

fn create_fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("origin.git");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&remote).unwrap();
    run_git(&remote, &["init", "-q", "--bare", "-b", "main"]);
    // A push does not pass `maintenance.auto=false` on to the other repository.
    // Maintenance would still run there in the background after the push, and
    // delete its lock while `template` reads the files.
    gitcomet_core::test_support::git_fixture::append_config_file(
        &remote.join("config"),
        &[("receive.autogc", "false")],
    );
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
        &repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
        ],
    );
    commit(&repo, "a.txt", "base\n", "init");
    run_git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    let mut config = FlowPreset::Classic.config("main");
    for topic in &mut config.topics {
        if topic.tag {
            topic.tag_prefix = "v".to_owned();
        }
    }
    save_settings(
        GixBackend.open(&repo).unwrap().as_ref(),
        &config,
        &CancellationToken::new(),
    )
    .unwrap();
    run_git(&repo, &["push", "-q", "-u", "origin", "main", "develop"]);
    Fixture { dir, repo, remote }
}

impl Fixture {
    fn template(&self) -> FixtureTemplate {
        let mut template = FixtureTemplate::default();
        template.read(self.dir.path(), Path::new(""));
        template
    }
}

// These fixtures contain only ordinary files and directories. Retain the
// empty directories (e.g. hooks/) and release the source TempDir immediately.
#[derive(Default)]
struct FixtureTemplate {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, Vec<u8>, fs::Permissions)>,
}

impl FixtureTemplate {
    fn read(&mut self, root: &Path, dir: &Path) {
        for entry in fs::read_dir(root.join(dir)).unwrap() {
            let entry = entry.unwrap();
            let path = dir.join(entry.file_name());
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                self.dirs.push(path.clone());
                self.read(root, &path);
            } else {
                assert!(kind.is_file(), "unexpected fixture entry: {path:?}");
                self.files.push((
                    path,
                    fs::read(entry.path()).unwrap(),
                    entry.metadata().unwrap().permissions(),
                ));
            }
        }
    }

    fn instantiate(&self) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for path in &self.dirs {
            fs::create_dir(dir.path().join(path)).unwrap();
        }
        for (path, data, permissions) in &self.files {
            let target = dir.path().join(path);
            fs::write(&target, data).unwrap();
            fs::set_permissions(&target, permissions.clone()).unwrap();
        }
        let remote = dir.path().join("origin.git");
        let repo = dir.path().join("repo");
        run_git(
            &repo,
            &["remote", "set-url", "origin", remote.to_str().unwrap()],
        );
        Fixture { dir, repo, remote }
    }
}

pub(crate) fn commit(repo: &Path, file: &str, contents: &str, message: &str) {
    fs::write(repo.join(file), contents).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", message]);
}

/// Starts `branch` from `base` with `commits` commits, as Start would.
pub(crate) fn topic(repo: &Path, branch: &str, base: &str, commits: &[(&str, &str)]) {
    run_git(repo, &["checkout", "-q", "-b", branch, base]);
    run_git(
        repo,
        &["config", &format!("gitflow.branch.{branch}.base"), base],
    );
    for (index, (file, contents)) in commits.iter().enumerate() {
        commit(repo, file, contents, &format!("{branch} {index}"));
    }
}

fn revisions<const N: usize>(repo: &Path, names: [&str; N]) -> [String; N] {
    let mut args = vec!["rev-parse", "--revs-only"];
    args.extend(names);
    args.push("--");
    git_stdout(repo, &args)
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .try_into()
        .expect("one object id per revision")
}

pub(crate) fn rev(repo: &Path, revision: &str) -> String {
    git_stdout(repo, &["rev-parse", revision]).trim().to_owned()
}

pub(crate) fn exists(repo: &Path, revision: &str) -> bool {
    git_output(repo, &["rev-parse", "--verify", "-q", revision])
        .status
        .success()
}

pub(crate) fn parents(repo: &Path, revision: &str) -> Vec<String> {
    git_stdout(repo, &["rev-list", "--parents", "-n", "1", revision])
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

pub(crate) fn head_branch(repo: &Path) -> String {
    git_stdout(repo, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned()
}

pub(crate) fn subject(repo: &Path, revision: &str) -> String {
    git_stdout(repo, &["log", "-1", "--format=%s", revision])
        .trim()
        .to_owned()
}

fn message(repo: &Path, revision: &str) -> String {
    git_stdout(repo, &["log", "-1", "--format=%B", revision])
        .trim_end()
        .to_owned()
}

/// Git's SQUASH_MSG names each squashed commit with its indented message.
fn lists_squashed_commits(message: &str, subjects: &[&str]) -> bool {
    message.starts_with("Squashed commit of the following:\n")
        && subjects
            .iter()
            .all(|subject| message.lines().any(|line| line == format!("    {subject}")))
}

pub(crate) fn config_value(repo: &Path, key: &str) -> Option<String> {
    let output = git_output(repo, &["config", "--get", key]);
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn clean(repo: &Path) -> bool {
    git_stdout(repo, &["status", "--porcelain", "--untracked-files=no"]).is_empty()
}

pub(crate) fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).unwrap()
}

pub(crate) fn read_config(repo: &dyn GitRepository) -> FlowConfig {
    let inputs = repo.git_flow_inputs(&CancellationToken::new()).unwrap();
    FlowConfig::parse(&inputs.config).config.unwrap()
}

pub(crate) fn snapshot(repo: &Path) -> GitFlowSnapshot {
    GitFlowSnapshot::from_inputs(
        &open(repo)
            .git_flow_inputs(&CancellationToken::new())
            .unwrap(),
    )
}

/// The dialog's defaults for finishing `branch`, changed by `change`, and the
/// plan it would preview.
pub(crate) fn preview(
    repo: &dyn GitRepository,
    branch: &str,
    change: impl FnOnce(&mut FinishOptions),
) -> (
    FinishOptions,
    std::result::Result<FlowPlan, Vec<FlowBlocker>>,
) {
    let config = read_config(repo);
    let type_id = branch.split('/').next().unwrap();
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    let request = FinishOptions::dialog_facts_request(type_id, branch);
    let facts = gather(repo, &config, &request, &CancellationToken::new()).unwrap();
    let mut options = FinishOptions::defaults(&config, topic, branch, &facts, None);
    change(&mut options);
    let plan = finish_plan(&config, &facts, &options);
    (options, plan)
}

pub(crate) fn finish_with(
    repo: &dyn GitRepository,
    branch: &str,
    change: impl FnOnce(&mut FinishOptions),
) -> Result<FlowOutcome> {
    let (options, plan) = preview(repo, branch, change);
    execute(
        repo,
        &FlowOptions::Finish(options),
        &plan.expect("the plan has no blockers"),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
}

pub(crate) fn finish(
    repo: &Path,
    branch: &str,
    change: impl FnOnce(&mut FinishOptions),
) -> Result<FlowOutcome> {
    finish_with(open(repo).as_ref(), branch, change)
}

pub(crate) fn completed(outcome: Result<FlowOutcome>) -> CommandOutput {
    match outcome {
        Ok(FlowOutcome::Completed { output, .. }) => output,
        Ok(FlowOutcome::PushFailed { error, .. }) => panic!("push failed: {error}"),
        Err(error) => panic!("finish failed: {error}"),
    }
}

pub(crate) fn continued(repo: &Path) -> CommandOutput {
    completed(continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    ))
}

pub(crate) fn stopped_at_conflicts(outcome: Result<FlowOutcome>) {
    match outcome {
        Err(error) => assert!(
            matches!(
                error.kind(),
                ErrorKind::Git(failure) if failure.id() == GitFailureId::StoppedAtConflicts
                    && failure.detail().is_some_and(|detail| detail.starts_with(PAUSED_AT_CONFLICTS))
            ),
            "{error}"
        ),
        Ok(outcome) => panic!("expected a conflict, got {outcome:?}"),
    }
}

pub(crate) fn paused(repo: &Path) -> Option<FlowPause> {
    match snapshot(repo).paused {
        Some(PausedOperation::Own { pause, .. }) => pause,
        other => panic!("expected GitComet's paused finish, got {other:?}"),
    }
}

pub(crate) fn refusal(error: gitcomet_core::error::Error) -> FlowRefusal {
    match error.kind() {
        ErrorKind::GitFlow(refusal) => refusal.clone(),
        other => panic!("expected a Git Flow refusal, got {other:?}"),
    }
}

#[test]
fn feature_finish_fast_forwards_one_commit_and_merges_two() {
    for (commits, merged_parents) in [(1, 1), (2, 2)] {
        let fixture = fixture();
        let repo = &fixture.repo;
        let files: Vec<(&str, &str)> = [("f1.txt", "1\n"), ("f2.txt", "2\n")][..commits].to_vec();
        topic(repo, "feature/x", "develop", &files);
        let tip = rev(repo, "feature/x");
        let develop = rev(repo, "develop");

        completed(finish(repo, "feature/x", |_| {}));

        assert_eq!(head_branch(repo), "develop");
        assert!(!exists(repo, "refs/heads/feature/x"));
        assert_eq!(config_value(repo, "gitflow.branch.feature/x.base"), None);
        let develop_parents = parents(repo, "develop");
        assert_eq!(develop_parents.len(), merged_parents, "{commits} commits");
        if merged_parents == 1 {
            assert_eq!(rev(repo, "develop"), tip);
        } else {
            assert_eq!(develop_parents, [develop, tip]);
            assert_eq!(
                subject(repo, "develop"),
                "Merge branch 'feature/x' into develop"
            );
        }
        assert!(clean(repo));
        assert_eq!(snapshot(repo).paused, None);
    }
}

#[test]
fn feature_finish_runs_every_merge_method() {
    let started = fixture();
    topic(
        &started.repo,
        "feature/x",
        "develop",
        &[("f1.txt", "1\n"), ("f2.txt", "2\n")],
    );
    let [tip, develop, tree] =
        revisions(&started.repo, ["feature/x", "develop", "feature/x^{tree}"]);
    let started = started.template();
    for method in [
        MergeMethod::MergeCommit,
        MergeMethod::MergeCommitUnlessSingle,
        MergeMethod::FastForward,
        MergeMethod::FastForwardOnly,
        MergeMethod::Squash,
    ] {
        let fixture = started.instantiate();
        let repo = &fixture.repo;

        completed(finish(repo, "feature/x", |options| options.method = method));

        assert_eq!(rev(repo, "develop^{tree}"), tree, "{method:?}");
        assert!(!exists(repo, "refs/heads/feature/x"), "{method:?}");
        let expected = match method {
            MergeMethod::MergeCommit | MergeMethod::MergeCommitUnlessSingle => {
                vec![develop.clone(), tip.clone()]
            }
            MergeMethod::FastForward | MergeMethod::FastForwardOnly => parents(repo, &tip),
            MergeMethod::Squash => vec![develop.clone()],
        };
        assert_eq!(parents(repo, "develop"), expected, "{method:?}");
        if method == MergeMethod::Squash {
            let message = message(repo, "develop");
            assert!(
                lists_squashed_commits(&message, &["feature/x 0", "feature/x 1"]),
                "{message}"
            );
            assert!(!repo.join(".git/SQUASH_MSG").exists());
        }
    }
}

#[test]
fn a_typed_squash_message_replaces_gits() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);

    completed(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::Squash;
        options.squash_message = Some("Add the login form\n\nWith validation.".to_owned());
    }));

    assert_eq!(
        message(repo, "develop"),
        "Add the login form\n\nWith validation."
    );
}

#[test]
fn feature_finish_rebases_first_then_fast_forwards() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(
        repo,
        "feature/x",
        "develop",
        &[("f1.txt", "1\n"), ("f2.txt", "2\n")],
    );
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d.txt", "d\n", "develop moved");
    let develop = rev(repo, "develop");
    run_git(repo, &["checkout", "-q", "feature/x"]);

    completed(finish(repo, "feature/x", |options| {
        options.rebase_first = true;
        options.method = MergeMethod::FastForwardOnly;
    }));

    assert_eq!(parents(repo, "develop~1"), [rev(repo, "develop~2")]);
    assert_eq!(rev(repo, "develop~2"), develop);
    assert_eq!(subject(repo, "develop"), "feature/x 1");
    assert!(!exists(repo, "refs/heads/feature/x"));
}

#[test]
fn release_finish_merges_into_main_tags_it_updates_develop_and_pushes_once() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["tag", "local-only"]);
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let tip = rev(repo, "release/1.4");
    let (main, develop) = (rev(repo, "main"), rev(repo, "develop"));

    let output = completed(finish(repo, "release/1.4", |options| options.push = true));

    assert_eq!(parents(repo, "main"), [main, tip.clone()]);
    assert_eq!(
        subject(repo, "main"),
        "Merge branch 'release/1.4' into main"
    );
    assert_eq!(rev(repo, "v1.4^{commit}"), rev(repo, "main"));
    assert_eq!(
        git_stdout(repo, &["cat-file", "-t", "refs/tags/v1.4"]).trim(),
        "tag"
    );
    assert_eq!(parents(repo, "develop"), [develop, rev(repo, "main")]);
    assert_eq!(subject(repo, "develop"), "Merge tag 'v1.4' into develop");
    assert_eq!(head_branch(repo), "develop");
    assert!(!exists(repo, "refs/heads/release/1.4"));
    let remote = &fixture.remote;
    assert_eq!(rev(remote, "main"), rev(repo, "main"));
    assert_eq!(rev(remote, "develop"), rev(repo, "develop"));
    assert_eq!(rev(remote, "refs/tags/v1.4"), rev(repo, "refs/tags/v1.4"));
    assert!(!exists(remote, "refs/tags/local-only"), "only the new tag");
    assert!(!exists(remote, "refs/heads/release/1.4"));
    assert!(
        output
            .stdout
            .contains("Push main, develop and v1.4 to origin"),
        "{}",
        output.stdout
    );
}

#[test]
fn hotfix_finish_reaches_an_open_release_and_lands_on_develop() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    topic(repo, "hotfix/1.3.1", "main", &[("h.txt", "fix\n")]);

    completed(finish(repo, "hotfix/1.3.1", |_| {}));

    let tagged = rev(repo, "v1.3.1^{commit}");
    assert_eq!(tagged, rev(repo, "main"));
    for branch in ["develop", "release/1.4"] {
        assert!(
            git_output(repo, &["merge-base", "--is-ancestor", &tagged, branch])
                .status
                .success(),
            "{branch}"
        );
        assert_eq!(parents(repo, branch).len(), 2, "{branch}");
    }
    assert_eq!(head_branch(repo), "develop");
    assert!(!exists(repo, "refs/heads/hotfix/1.3.1"));
}

#[test]
fn nobackmerge_merges_the_branch_and_nodevelopmerge_skips_develop() {
    let first = fixture();
    let repo = &first.repo;
    run_git(
        repo,
        &["config", "gitflow.release.finish.nobackmerge", "true"],
    );
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let tip = rev(repo, "release/1.4");
    completed(finish(repo, "release/1.4", |_| {}));
    assert_eq!(parents(repo, "develop")[1], tip);
    assert_eq!(
        subject(repo, "develop"),
        "Merge branch 'release/1.4' into develop"
    );

    let second = fixture();
    let repo = &second.repo;
    run_git(
        repo,
        &["config", "gitflow.release.finish.nodevelopmerge", "true"],
    );
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let develop = rev(repo, "develop");
    completed(finish(repo, "release/1.4", |_| {}));
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(head_branch(repo), "main");
    assert_eq!(rev(repo, "v1.4^{commit}"), rev(repo, "main"));
}

/// `feature/x` and `develop` both change `a.txt`.
pub(crate) fn conflicting_feature(repo: &Path) {
    topic(repo, "feature/x", "develop", &[("a.txt", "feature\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "a.txt", "develop\n", "develop edit");
    run_git(repo, &["checkout", "-q", "feature/x"]);
}

#[test]
fn a_conflicting_merge_pauses_and_continue_completes_it() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    let tip = rev(repo, "feature/x");
    let opened = open(repo);
    let (options, plan) = preview(opened.as_ref(), "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    });
    let (options, plan) = (FlowOptions::Finish(options), plan.unwrap());
    let run = || {
        execute(
            opened.as_ref(),
            &options,
            &plan,
            SubmodulePushGuard::Check,
            &CancellationToken::new(),
        )
    };

    stopped_at_conflicts(run());
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    assert_eq!(refusal(run().unwrap_err()), FlowRefusal::OperationPaused);

    fs::write(repo.join("a.txt"), "resolved\n").unwrap();
    run_git(repo, &["add", "a.txt"]);
    continued(repo);

    assert_eq!(parents(repo, "develop")[1], tip);
    assert_eq!(
        subject(repo, "develop"),
        "Merge branch 'feature/x' into develop"
    );
    assert!(!exists(repo, "refs/heads/feature/x"));
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn continue_picks_up_a_merge_the_user_committed() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    let tip = rev(repo, "feature/x");
    stopped_at_conflicts(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    }));
    fs::write(repo.join("a.txt"), "resolved\n").unwrap();
    run_git(repo, &["commit", "-qam", "resolved by hand"]);
    let merged = rev(repo, "develop");

    continued(repo);

    assert_eq!(rev(repo, "develop"), merged);
    assert_eq!(parents(repo, "develop")[1], tip);
    assert!(!exists(repo, "refs/heads/feature/x"));
}

#[test]
fn abort_restores_every_branch_and_removes_the_tag() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "develop"]);
    topic(repo, "release/1.4", "develop", &[("a.txt", "release\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "a.txt", "develop\n", "develop edit");
    run_git(repo, &["checkout", "-q", "release/1.4"]);
    let (main, develop, tip) = (
        rev(repo, "main"),
        rev(repo, "develop"),
        rev(repo, "release/1.4"),
    );

    stopped_at_conflicts(finish(repo, "release/1.4", |_| {}));
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    assert!(exists(repo, "refs/tags/v1.4"));
    assert_ne!(rev(repo, "main"), main);

    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert_eq!(rev(repo, "main"), main);
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(rev(repo, "release/1.4"), tip);
    assert!(!exists(repo, "refs/tags/v1.4"));
    assert_eq!(head_branch(repo), "release/1.4");
    assert!(!repo.join(".git/MERGE_HEAD").exists());
    assert!(clean(repo));
    assert_eq!(snapshot(repo).paused, None);
    let error = abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap_err();
    assert_eq!(refusal(error), FlowRefusal::NothingPaused);
}

#[test]
fn after_an_abort_cut_off_past_its_journal_only_abort_goes_on() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("a.txt", "release\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "a.txt", "develop\n", "develop edit");
    run_git(repo, &["checkout", "-q", "release/1.4"]);
    let (main, develop, tip) = (
        rev(repo, "main"),
        rev(repo, "develop"),
        rev(repo, "release/1.4"),
    );
    stopped_at_conflicts(finish(repo, "release/1.4", |_| {}));

    let cut = CutOff {
        inner: open(repo),
        saves: AtomicUsize::new(1),
        during_pre_hook: None,
        cancel_after_post_hook: None,
    };
    abort_operation(&cut, &CancellationToken::new()).unwrap_err();

    assert!(matches!(
        snapshot(repo).paused,
        Some(PausedOperation::Aborting { .. })
    ));
    let error = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();
    assert_eq!(refusal(error), FlowRefusal::AbortUnfinished);
    assert_eq!(rev(repo, "main"), main);
    assert!(!repo.join(".git/MERGE_HEAD").exists());

    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert_eq!(rev(repo, "main"), main);
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(rev(repo, "release/1.4"), tip);
    assert!(!exists(repo, "refs/tags/v1.4"));
    assert_eq!(head_branch(repo), "release/1.4");
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn abort_after_a_rebase_stops_puts_the_branch_back() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

    let outcome = finish(repo, "feature/x", |options| options.rebase_first = true);
    assert!(outcome.is_err());
    assert_eq!(paused(repo), Some(FlowPause::Rebase));

    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert_eq!(rev(repo, "feature/x"), tip);
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(head_branch(repo), "feature/x");
    assert!(!repo.join(".git/rebase-merge").exists());
}

#[test]
fn a_squash_conflict_pauses_then_continue_commits_it_or_abort_resets_the_target() {
    for resolve in [true, false] {
        let fixture = fixture();
        let repo = &fixture.repo;
        conflicting_feature(repo);
        let develop = rev(repo, "develop");

        stopped_at_conflicts(finish(repo, "feature/x", |options| {
            options.method = MergeMethod::Squash;
        }));
        assert_eq!(paused(repo), Some(FlowPause::Squash));
        assert!(!repo.join(".git/MERGE_HEAD").exists());

        if resolve {
            fs::write(repo.join("a.txt"), "resolved\n").unwrap();
            run_git(repo, &["add", "a.txt"]);
            continued(repo);
            assert_eq!(parents(repo, "develop"), std::slice::from_ref(&develop));
            let message = message(repo, "develop");
            assert!(
                lists_squashed_commits(&message, &["feature/x 0"]),
                "{message}"
            );
            assert!(!exists(repo, "refs/heads/feature/x"));
        } else {
            abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
            assert_eq!(rev(repo, "develop"), develop);
            assert_eq!(head_branch(repo), "feature/x");
            assert!(clean(repo));
        }
        assert_eq!(snapshot(repo).paused, None);
    }
}

#[test]
fn an_already_merged_branch_still_gets_its_tag_updates_and_deletion() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(
        repo,
        &["merge", "-q", "--no-ff", "--no-edit", "release/1.4"],
    );
    let main = rev(repo, "main");

    completed(finish(repo, "release/1.4", |_| {}));

    assert_eq!(rev(repo, "main"), main, "no second merge");
    assert_eq!(rev(repo, "v1.4^{commit}"), main);
    assert_eq!(parents(repo, "develop")[1], main);
    assert!(!exists(repo, "refs/heads/release/1.4"));
}

#[test]
fn a_finish_stops_before_any_change_when_the_branch_moved_after_the_preview() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    let opened = open(repo);
    let (options, plan) = preview(opened.as_ref(), "feature/x", |_| {});
    commit(repo, "f2.txt", "2\n", "after the preview");
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

    let error = execute(
        opened.as_ref(),
        &FlowOptions::Finish(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();

    assert_eq!(refusal(error), FlowRefusal::PlanChanged);
    assert_eq!(
        (rev(repo, "feature/x"), rev(repo, "develop")),
        (tip, develop)
    );
    assert_eq!(head_branch(repo), "feature/x");
    assert_eq!(
        opened
            .git_flow_inputs(&CancellationToken::new())
            .unwrap()
            .state_files
            .own_operation,
        None
    );
}

#[test]
fn a_finish_stops_before_any_change_when_its_target_moved_after_the_preview() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(
        repo,
        "feature/x",
        "develop",
        &[("f1.txt", "1\n"), ("f2.txt", "2\n")],
    );
    let opened = open(repo);
    let (options, plan) = preview(opened.as_ref(), "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    });
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d.txt", "develop\n", "after the preview");
    run_git(repo, &["checkout", "-q", "feature/x"]);
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

    let error = execute(
        opened.as_ref(),
        &FlowOptions::Finish(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();

    assert_eq!(refusal(error), FlowRefusal::PlanChanged);
    assert_eq!(
        (rev(repo, "feature/x"), rev(repo, "develop")),
        (tip, develop)
    );
}

/// Pushes a commit to `origin`'s `branch` from another clone.
fn advance_remote(fixture: &Fixture, branch: &str) {
    let other = fixture.repo.parent().unwrap().join("other");
    if !other.exists() {
        run_git(
            fixture.repo.parent().unwrap(),
            &["clone", "-q", fixture.remote.to_str().unwrap(), "other"],
        );
        gitcomet_core::test_support::git_fixture::append_config(
            &other,
            &[
                ("user.name", "Other"),
                ("user.email", "other@example.com"),
                ("commit.gpgsign", "false"),
            ],
        );
    }
    run_git(&other, &["checkout", "-q", branch]);
    run_git(&other, &["pull", "-q", "--ff-only"]);
    commit(
        &other,
        &format!("{}.txt", branch.replace('/', "-")),
        "remote\n",
        "remote work",
    );
    run_git(&other, &["push", "-q", "origin", branch]);
}

#[test]
fn a_stale_target_fast_forwards_first_and_a_behind_branch_is_refused() {
    let stale = fixture();
    let repo = &stale.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    run_git(repo, &["push", "-q", "-u", "origin", "feature/x"]);
    advance_remote(&stale, "develop");
    run_git(repo, &["fetch", "-q", "origin"]);
    let remote_develop = rev(repo, "origin/develop");

    completed(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    }));
    assert_eq!(parents(repo, "develop")[0], remote_develop);

    let published = fixture_with_published_feature();
    let repo = &published.repo;
    advance_remote(&published, "feature/x");
    run_git(repo, &["fetch", "-q", "origin"]);
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    assert_eq!(
        plan,
        Err(vec![FlowBlocker::BehindRemote {
            branch: "feature/x".to_owned(),
            diverged: false,
        }])
    );
}

fn fixture_with_published_feature() -> Fixture {
    let fixture = fixture();
    topic(&fixture.repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    run_git(&fixture.repo, &["push", "-q", "-u", "origin", "feature/x"]);
    fixture
}

#[test]
fn the_remote_branch_is_deleted_only_when_chosen() {
    for delete_remote in [false, true] {
        let fixture = fixture_with_published_feature();
        let repo = &fixture.repo;
        completed(finish(repo, "feature/x", |options| {
            options.delete_remote = delete_remote;
        }));
        assert_eq!(
            exists(&fixture.remote, "refs/heads/feature/x"),
            !delete_remote
        );
        assert_eq!(
            exists(repo, "refs/remotes/origin/feature/x"),
            !delete_remote
        );
    }
}

#[test]
fn a_rejected_push_leaves_the_local_finish_complete_and_a_retry_succeeds() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let marker = fixture.remote.join("reject-once");
    fs::write(&marker, "").unwrap();
    gitcomet_core::test_support::script::write_executable(
        &fixture.remote.join("hooks/pre-receive"),
        &format!(
            "#!/bin/sh\nif [ -e '{0}' ]; then rm '{0}'; exit 1; fi\nexit 0\n",
            marker.display()
        ),
    );
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    let remote_develop = rev(&fixture.remote, "develop");

    let outcome = finish(repo, "feature/x", |options| options.push = true).unwrap();
    let FlowOutcome::PushFailed { local, .. } = outcome else {
        panic!("expected the push to fail, got {outcome:?}");
    };
    assert!(
        local.stdout.contains("Delete feature/x"),
        "{}",
        local.stdout
    );
    assert!(!exists(repo, "refs/heads/feature/x"));
    assert_eq!(head_branch(repo), "develop");
    assert_eq!(rev(&fixture.remote, "develop"), remote_develop);
    assert_eq!(paused(repo), Some(FlowPause::Push));

    continued(repo);

    assert_eq!(rev(&fixture.remote, "develop"), rev(repo, "develop"));
    assert_eq!(snapshot(repo).paused, None);
}

/// Delegates to the backend, but cuts the run off: the save after `saves`
/// successful ones fails, as if the process died just after a step changed
/// the repository and before its record was saved.
pub(crate) struct CutOff {
    pub(crate) inner: Arc<dyn GitRepository>,
    pub(crate) during_pre_hook: Option<Box<dyn Fn() + Send + Sync>>,
    pub(crate) saves: AtomicUsize,
    /// Cancelled once a post-hook has run.
    pub(crate) cancel_after_post_hook: Option<CancellationToken>,
}

/// Forwards methods of a wrapper to its `inner` repository.
macro_rules! delegate {
    ($($name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name(&self $(, $arg: $ty)*) -> $ret {
            self.inner.$name($($arg),*)
        })*
    };
}
pub(crate) use delegate;

impl GitRepository for CutOff {
    fn spec(&self) -> &RepoSpec {
        self.inner.spec()
    }

    fn store_git_flow_operation(&self, record: Option<&str>) -> Result<()> {
        if self.saves.load(Ordering::SeqCst) == 0 {
            return Err(gitcomet_core::error::Error::new(ErrorKind::Backend(
                "cut off".to_owned(),
            )));
        }
        self.saves.fetch_sub(1, Ordering::SeqCst);
        self.inner.store_git_flow_operation(record)
    }

    fn run_git_flow_hook(
        &self,
        request: &gitcomet_core::git_flow::hooks::FlowHookRequest,
        cancellation: &CancellationToken,
    ) -> Result<Option<CommandOutput>> {
        if request.name.starts_with("pre-")
            && let Some(run) = &self.during_pre_hook
        {
            run();
        }
        let output = self.inner.run_git_flow_hook(request, cancellation);
        if let Some(token) = &self.cancel_after_post_hook
            && request.name.starts_with("post-")
        {
            token.cancel();
        }
        output
    }

    delegate! {
        acquire_operation_lease(&self) -> Result<RepositoryOperationLease>;
        acquire_git_flow_lease(&self) -> Result<RepositoryOperationLease>;
        git_flow_merge(&self, reference: &str, options: &MergeOptions) -> Result<CommandOutput>;
        git_flow_rebase(&self, onto: &str) -> Result<CommandOutput>;
        log_head_page(&self, limit: usize, cursor: Option<&LogCursor>, cancellation: &CancellationToken) -> Result<Arc<LogPage>>;
        commit_details(&self, id: &CommitId) -> Result<CommitDetails>;
        reflog_head(&self, limit: usize) -> Result<Vec<ReflogEntry>>;
        current_branch(&self, cancellation: &CancellationToken) -> Result<String>;
        head_tracking(&self, cancellation: &CancellationToken) -> Result<gitcomet_core::domain::HeadTracking>;
        list_branches(&self, cancellation: &CancellationToken) -> Result<Vec<Branch>>;
        list_remotes(&self, cancellation: &CancellationToken) -> Result<Vec<Remote>>;
        list_remote_branches(&self, cancellation: &CancellationToken) -> Result<Vec<RemoteBranch>>;
        list_tags(&self, cancellation: &CancellationToken) -> Result<Vec<Tag>>;
        list_worktrees(&self, cancellation: &CancellationToken) -> Result<Vec<Worktree>>;
        status(&self, cancellation: &CancellationToken) -> Result<RepoStatus>;
        diff_unified(&self, target: &DiffTarget) -> Result<String>;
        resolve_commit(&self, reference: &CommitId) -> Result<gitcomet_core::domain::Commit>;
        ref_divergence(&self, left: &CommitId, right: &CommitId, cancellation: &CancellationToken) -> Result<UpstreamDivergence>;
        commit_is_ancestor(&self, ancestor: &CommitId, descendant: &CommitId) -> Result<bool>;
        sequencer_state(&self, cancellation: &CancellationToken) -> Result<SequencerState>;
        merge_commit_message(&self, cancellation: &CancellationToken) -> Result<Option<String>>;
        git_flow_inputs(&self, cancellation: &CancellationToken) -> Result<gitcomet_core::git_flow::inputs::GitFlowInputs>;
        apply_git_flow_config(&self, edits: &[gitcomet_core::git_flow::settings::ConfigEdit]) -> Result<()>;
        clear_foreign_git_flow_state(&self, files: &[gitcomet_core::git_flow::inputs::ForeignStateFile]) -> Result<()>;
        apply_branch_updates_with_output(&self, updates: &[BranchUpdate]) -> Result<CommandOutput>;
        recover_branch_updates_with_output(&self, updates: &[BranchUpdate]) -> Result<CommandOutput>;
        push_refs_with_lease_with_output(&self, remote: &str, updates: &[RemoteRefUpdate], atomic: bool) -> Result<CommandOutput>;
        create_branch(&self, name: &str, target: &CommitId) -> Result<()>;
        delete_branch(&self, name: &str) -> Result<()>;
        delete_branch_force(&self, name: &str) -> Result<()>;
        checkout_branch(&self, name: &str) -> Result<()>;
        checkout_commit(&self, id: &CommitId) -> Result<()>;
        stash_create(&self, message: &str, include_untracked: bool) -> Result<()>;
        stash_list(&self, cancellation: &CancellationToken) -> Result<Vec<StashEntry>>;
        stash_apply(&self, commit: &CommitId) -> Result<()>;
        stash_drop(&self, index: usize) -> Result<()>;
        stage(&self, paths: &[&Path]) -> Result<()>;
        unstage(&self, paths: &[&Path]) -> Result<()>;
        commit_with_outcome(&self, message: &str) -> Result<CommitOperationOutcome>;
        commit_with_hooks(&self, message: &str, identity: Option<&gitcomet_core::commit_identity::CommitIdentity>, hooks: GitHooks) -> Result<CommitOperationOutcome>;
        rebase_with_output(&self, onto: &str) -> Result<CommandOutput>;
        rebase_continue_with_output(&self) -> Result<CommandOutput>;
        rebase_abort_with_output(&self) -> Result<CommandOutput>;
        merge_ref_with_output(&self, reference: &str, options: &MergeOptions) -> Result<CommandOutput>;
        squash_ref_with_output(&self, reference: &str) -> Result<CommandOutput>;
        prepared_squash_message(&self) -> Result<String>;
        merge_abort_with_output(&self) -> Result<CommandOutput>;
        reset_with_output(&self, target: &str, mode: ResetMode) -> Result<CommandOutput>;
        create_tag_with_output(&self, name: &str, target: &str, kind: &TagKind) -> Result<CommandOutput>;
        git_flow_pending(&self, cancellation: &CancellationToken) -> Result<gitcomet_core::git_flow::record::PendingGit>;
        git_flow_squash_tree(&self, commit: Option<&CommitId>) -> Result<CommitId>;
        git_flow_abort_squash(&self) -> Result<CommandOutput>;
        git_flow_tag_object(&self, tag: &str) -> Result<Option<CommitId>>;
        delete_git_flow_tag(&self, tag: &str, expected: &CommitId) -> Result<bool>;
        delete_tag_with_output(&self, name: &str) -> Result<CommandOutput>;
        fetch_all(&self, prune: bool) -> Result<CommandOutput>;
        pull(&self, mode: PullMode, scope: PullFetchScope) -> Result<CommandOutput>;
        push_with_output(&self) -> Result<CommandOutput>;
        discard_worktree_changes_with_submodules(
            &self,
            paths: &[&Path],
            policy: gitcomet_core::submodule_checkout::SubmoduleCheckoutPolicy,
            target: gitcomet_core::submodule_checkout::DiscardTarget
        ) -> Result<gitcomet_core::submodule_checkout::SubmoduleCheckoutReport>;
    }
}

/// What a finished release looks like, whatever commit ids it made.
fn assert_release_finished(fixture: &Fixture, main: &str, develop: &str, tip: &str) {
    let repo = &fixture.repo;
    assert_eq!(parents(repo, "main"), [main.to_owned(), tip.to_owned()]);
    let [main_tip, develop_tip, tag, tagged_commit] =
        revisions(repo, ["main", "develop", "refs/tags/v1.4", "v1.4^{commit}"]);
    assert_eq!(tagged_commit, main_tip);
    assert_eq!(parents(repo, "develop"), [develop, &main_tip]);
    assert!(!exists(repo, "refs/heads/release/1.4"));
    assert_eq!(head_branch(repo), "develop");
    assert!(clean(repo));
    let [remote_main, remote_develop, remote_tag] =
        revisions(&fixture.remote, ["main", "develop", "refs/tags/v1.4"]);
    assert_eq!(remote_main, main_tip, "main");
    assert_eq!(remote_develop, develop_tip, "develop");
    assert_eq!(remote_tag, tag, "refs/tags/v1.4");
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn a_merged_finish_cut_off_after_any_step_completes_on_continue() {
    finish_cut_off_after_any_step_completes(MergeMethod::MergeCommit);
}

#[test]
fn a_squashed_finish_cut_off_after_any_step_completes_on_continue() {
    finish_cut_off_after_any_step_completes(MergeMethod::Squash);
}

fn finish_cut_off_after_any_step_completes(method: MergeMethod) {
    let options = |options: &mut FinishOptions| {
        options.push = true;
        options.method = method;
    };
    let started = fixture();
    let repo = &started.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    let plan = preview(open(repo).as_ref(), "release/1.4", options).1;
    // One save before the first step, and at most two in each: one
    // before its change, one after it.
    let most = plan.expect("the plan has no blockers").steps.len() * 2 + 1;
    let [main, develop, tip] = revisions(repo, ["main", "develop", "release/1.4"]);
    let started = started.template();
    let mut last_outcome = String::new();
    for saves in 1.. {
        assert!(
            saves <= most,
            "{method:?} never finished within {most} saves; last outcome: {last_outcome}"
        );
        let fixture = started.instantiate();
        let repo = &fixture.repo;
        let cut = CutOff {
            inner: open(repo),
            saves: AtomicUsize::new(saves),
            during_pre_hook: None,
            cancel_after_post_hook: None,
        };
        let outcome = finish_with(&cut, "release/1.4", options);
        last_outcome = format!("{outcome:?}");
        let finished = matches!(outcome, Ok(FlowOutcome::Completed { .. }));
        if !finished {
            assert!(
                outcome.is_err(),
                "{method:?} after {saves} saves: {outcome:?}"
            );
            continued(repo);
        }
        if method == MergeMethod::MergeCommit {
            assert_release_finished(&fixture, &main, &develop, &tip);
        } else {
            assert_eq!(
                parents(repo, "main"),
                std::slice::from_ref(&main),
                "after {saves} saves"
            );
            let [tagged_commit, main_tip, develop_tip] =
                revisions(repo, ["v1.4^{commit}", "main", "develop"]);
            assert_eq!(tagged_commit, main_tip);
            assert_eq!(rev(&fixture.remote, "develop"), develop_tip);
        }
        if finished {
            assert!(saves > 6, "{method:?} cut off at only {saves} points");
            break;
        }
    }
}

/// A release whose finish git-flow-next paused at `step`, having done what
/// comes before it; `release/1.4` is also on the remote.
fn next_paused_release(step: &str) -> Fixture {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1.4\n")]);
    run_git(repo, &["push", "-q", "-u", "origin", "release/1.4"]);
    run_git(repo, &["checkout", "-q", "main"]);
    let steps = ["merge", "create_tag", "update_children", "delete_branch"];
    let reached = steps.iter().position(|known| *known == step).unwrap();
    if reached == 0 {
        run_git(
            repo,
            &["merge", "-q", "--no-ff", "--no-commit", "release/1.4"],
        );
    } else {
        run_git(
            repo,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "Merge branch 'release/1.4' into main",
                "release/1.4",
            ],
        );
    }
    if reached >= 2 {
        run_git(repo, &["tag", "-a", "-m", "Release 1.4", "v1.4"]);
    }
    if reached >= 3 {
        run_git(repo, &["checkout", "-q", "develop"]);
        run_git(repo, &["merge", "-q", "--no-ff", "--no-edit", "v1.4"]);
    }
    let state = format!(
        r#"{{"action":"finish","branchType":"release","branchName":"1.4","currentStep":"{step}","parentBranch":"main","mergeStrategy":"merge","fullBranchName":"release/1.4","childBranches":["develop"],"updatedBranches":[],"shouldTag":true,"tagName":"v1.4","tagMessage":"Release 1.4"}}"#
    );
    let path = repo.join(".git/gitflow/state/merge.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, state).unwrap();
    fixture
}

#[test]
fn a_git_flow_next_finish_continues_from_each_entry_state() {
    for step in ["merge", "create_tag", "update_children", "delete_branch"] {
        let fixture = next_paused_release(step);
        let repo = &fixture.repo;
        assert!(
            matches!(snapshot(repo).paused, Some(PausedOperation::GitFlowNext(_))),
            "{step}"
        );

        continued(repo);

        assert_eq!(parents(repo, "main").len(), 2, "{step}");
        assert_eq!(rev(repo, "v1.4^{commit}"), rev(repo, "main"), "{step}");
        assert_eq!(parents(repo, "develop")[1], rev(repo, "main"), "{step}");
        assert_eq!(head_branch(repo), "develop", "{step}");
        assert!(!exists(repo, "refs/heads/release/1.4"), "{step}");
        assert!(
            exists(&fixture.remote, "refs/heads/release/1.4"),
            "{step}: the remote branch is never deleted"
        );
        assert!(
            !repo.join(".git/gitflow/state/merge.json").exists(),
            "{step}"
        );
        assert_eq!(snapshot(repo).paused, None, "{step}");
    }
}

#[test]
fn an_avh_feature_finish_continues_from_a_merge_in_progress_or_committed() {
    for committed in [false, true] {
        let fixture = fixture();
        let repo = &fixture.repo;
        topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
        run_git(repo, &["checkout", "-q", "develop"]);
        commit(repo, "d.txt", "d\n", "develop moved");
        let tip = rev(repo, "feature/x");
        let mut merge = vec!["merge", "-q", "--no-ff"];
        merge.extend(if committed {
            ["--no-edit"]
        } else {
            ["--no-commit"]
        });
        merge.push("feature/x");
        run_git(repo, &merge);
        let path = repo.join(".git/.gitflow/MERGE_BASE");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "develop\n").unwrap();

        continued(repo);

        assert_eq!(parents(repo, "develop")[1], tip, "committed: {committed}");
        assert!(!exists(repo, "refs/heads/feature/x"));
        assert!(!path.exists());
        assert!(clean(repo));
    }
}

#[test]
fn abort_gives_up_another_tools_paused_finish_without_moving_branches() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    run_git(repo, &["checkout", "-q", "develop"]);
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));
    assert!(
        !git_output(repo, &["merge", "--no-ff", "feature/x"])
            .status
            .success()
    );
    let path = repo.join(".git/.gitflow/MERGE_BASE");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "develop\n").unwrap();

    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert!(!repo.join(".git/MERGE_HEAD").exists());
    assert!(!path.exists());
    assert_eq!(
        (rev(repo, "feature/x"), rev(repo, "develop")),
        (tip, develop)
    );
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn discard_keeps_another_tools_readable_paused_finish() {
    let fixture = next_paused_release("merge");
    let repo = &fixture.repo;
    let next = repo.join(".git/gitflow/state/merge.json");
    let avh = repo.join(".git/.gitflow/MERGE_BASE");
    fs::create_dir_all(avh.parent().unwrap()).unwrap();
    fs::write(&avh, "main\n").unwrap();
    let record = repo
        .join(".git")
        .join(gitcomet_core::identity::current().directory_name())
        .join("flow-operation.json");
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, "{").unwrap();

    discard_unreadable_record(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert!(!record.exists());
    assert!(next.exists() && avh.exists());
    assert!(matches!(
        snapshot(repo).paused,
        Some(PausedOperation::GitFlowNext(_))
    ));

    fs::write(&next, "{").unwrap();
    discard_unreadable_record(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert!(!next.exists());
    assert!(avh.exists());
}

#[test]
fn only_an_unreadable_record_is_discarded() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let discard = || discard_unreadable_record(open(repo).as_ref(), &CancellationToken::new());
    assert_eq!(refusal(discard().unwrap_err()), FlowRefusal::NothingPaused);
    let record = repo
        .join(".git")
        .join(gitcomet_core::identity::current().directory_name())
        .join("flow-operation.json");
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, "{").unwrap();
    let error = abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap_err();
    assert!(matches!(refusal(error), FlowRefusal::RecordUnreadable(_)));

    discard().unwrap();

    assert!(!record.exists());
    assert!(snapshot(repo).problems.is_empty());

    conflicting_feature(repo);
    let opened = open(repo);
    let (options, plan) = preview(opened.as_ref(), "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    });
    stopped_at_conflicts(execute(
        opened.as_ref(),
        &FlowOptions::Finish(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    ));
    assert_eq!(
        refusal(discard().unwrap_err()),
        FlowRefusal::OperationPaused
    );
    assert_eq!(paused(repo), Some(FlowPause::Merge));
}

#[test]
fn a_plain_conflicting_merge_is_not_a_paused_finish() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    run_git(repo, &["checkout", "-q", "develop"]);
    assert!(!git_output(repo, &["merge", "feature/x"]).status.success());

    assert_eq!(snapshot(repo).paused, None);
    let error = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();
    assert_eq!(refusal(error), FlowRefusal::NothingPaused);
    assert!(repo.join(".git/MERGE_HEAD").exists());
}

#[test]
fn a_finish_paused_in_one_worktree_is_invisible_in_another() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    run_git(repo, &["checkout", "-q", "--detach"]);
    let linked = repo.parent().unwrap().join("linked");
    run_git(
        repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "develop"],
    );

    stopped_at_conflicts(finish(&linked, "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    }));

    assert_eq!(paused(&linked), Some(FlowPause::Merge));
    assert_eq!(snapshot(repo).paused, None);
    let error = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();
    assert_eq!(refusal(error), FlowRefusal::NothingPaused);
}

#[test]
fn a_finish_leaves_submodules_at_the_landing_branch_commits() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let library = repo.parent().unwrap().join("library");
    fs::create_dir_all(&library).unwrap();
    run_git(&library, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
        &library,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    commit(&library, "lib.txt", "1\n", "lib 1");
    run_git(&library, &["tag", "one"]);
    commit(&library, "lib.txt", "2\n", "lib 2");
    run_git(repo, &["checkout", "-q", "develop"]);
    run_git(
        repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            library.to_str().unwrap(),
            "lib",
        ],
    );
    run_git(&repo.join("lib"), &["checkout", "-q", "one"]);
    run_git(repo, &["commit", "-qam", "add lib at one"]);
    run_git(repo, &["push", "-q", "origin", "develop"]);
    topic(repo, "release/1.4", "develop", &[]);
    run_git(&repo.join("lib"), &["checkout", "-q", "main"]);
    run_git(repo, &["commit", "-qam", "lib at two"]);
    let bumped = rev(repo, "release/1.4:lib");

    completed(finish(repo, "release/1.4", |_| {}));

    assert_eq!(head_branch(repo), "develop");
    assert_eq!(rev(repo, "develop:lib"), bumped);
    assert_eq!(rev(repo, "main:lib"), bumped);
    assert_eq!(rev(&repo.join("lib"), "HEAD"), bumped);
    assert!(
        !git_stdout(repo, &["submodule", "status"]).starts_with('+'),
        "the submodule is at the landing branch's commit"
    );
}

#[test]
fn a_dirty_worktree_refuses_a_fresh_finish() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    fs::write(repo.join("a.txt"), "dirty\n").unwrap();
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    assert_eq!(plan, Err(vec![FlowBlocker::DirtyWorktree]));
}

/// `feature/x` with one commit, checked out in its own worktree, which Git
/// Flow made when `managed`; the main worktree is on `develop`.
pub(crate) fn feature_in_its_own_worktree(repo: &Path, managed: bool) -> PathBuf {
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    let worktree = repo.parent().unwrap().join("feature-x");
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "feature/x",
        ],
    );
    if managed {
        run_git(
            repo,
            &["config", "gitflow.worktree.feature/x.managed", "true"],
        );
    }
    worktree
}

fn removed_worktree(repo: &Path) -> Option<PathBuf> {
    let inputs = open(repo)
        .git_flow_inputs(&CancellationToken::new())
        .unwrap();
    FlowOperationRecord::parse(&inputs.state_files.own_operation.unwrap())
        .unwrap()
        .removed_worktree
}

fn listed_worktrees(repo: &Path) -> usize {
    git_stdout(repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count()
}

#[test]
fn a_finish_removes_the_clean_worktree_git_flow_made_for_the_branch() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    let feature = rev(repo, "feature/x");

    completed(finish(repo, "feature/x", |_| {}));

    assert!(!worktree.exists());
    assert_eq!(listed_worktrees(repo), 1);
    assert!(!exists(repo, "refs/heads/feature/x"));
    assert_eq!(rev(repo, "develop"), feature);
    assert_eq!(head_branch(repo), "develop");
    assert_eq!(
        config_value(repo, "gitflow.worktree.feature/x.managed"),
        None
    );
    assert!(removed_worktree(repo).is_some());
}

#[test]
fn a_finish_detaches_a_branch_worktree_it_does_not_remove_and_keeps_its_files() {
    for managed in [false, true] {
        let fixture = fixture();
        let repo = &fixture.repo;
        let worktree = feature_in_its_own_worktree(repo, managed);
        fs::write(worktree.join("notes.txt"), "mine\n").unwrap();
        let feature = rev(repo, "feature/x");

        completed(finish(repo, "feature/x", |_| {}));

        assert_eq!(
            fs::read_to_string(worktree.join("notes.txt")).unwrap(),
            "mine\n"
        );
        assert!(
            !git_output(&worktree, &["symbolic-ref", "-q", "HEAD"])
                .status
                .success(),
            "managed: {managed}"
        );
        assert_eq!(rev(&worktree, "HEAD"), feature);
        assert!(!exists(repo, "refs/heads/feature/x"));
        assert_eq!(
            config_value(repo, "gitflow.worktree.feature/x.managed"),
            None
        );
        assert_eq!(removed_worktree(repo), None);
    }
}

#[test]
fn a_managed_key_outside_the_local_config_never_lets_a_finish_remove_a_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, false);
    run_git(repo, &["config", "extensions.worktreeConfig", "true"]);
    run_git(
        repo,
        &[
            "config",
            "--worktree",
            "gitflow.worktree.feature/x.managed",
            "true",
        ],
    );
    let inputs = open(repo)
        .git_flow_inputs(&CancellationToken::new())
        .unwrap();
    assert!(
        inputs
            .config
            .iter()
            .any(|entry| entry.key == "gitflow.worktree.feature/x.managed"
                && entry.scope == ConfigScope::Worktree)
    );

    completed(finish(repo, "feature/x", |_| {}));

    assert!(worktree.exists());
    assert_eq!(listed_worktrees(repo), 2);
    assert_eq!(removed_worktree(repo), None);
}

#[test]
fn finishing_from_the_linked_topic_uses_the_main_worktree_when_the_target_is_free() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    run_git(repo, &["checkout", "-q", "main"]);

    let feature = rev(&worktree, "HEAD");
    completed(finish(&worktree, "feature/x", |_| {}));
    assert_eq!(head_branch(repo), "develop");
    assert_eq!(rev(repo, "HEAD"), feature);
    assert!(!worktree.exists());
    assert!(!exists(repo, "feature/x"));
}

#[test]
fn finish_from_a_linked_hotfix_uses_the_existing_target_and_records_the_run_there() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "hotfix/fix", "main", &[("fix.txt", "fixed\n")]);
    let fix = rev(repo, "HEAD");
    run_git(repo, &["checkout", "-q", "main"]);
    let worktree = repo.parent().unwrap().join("hotfix");
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "hotfix/fix",
        ],
    );
    let source = open(&worktree);
    let destination = open(repo);
    completed(finish_with(source.as_ref(), "hotfix/fix", |_| {}));

    assert!(clean(repo));
    assert_eq!(fs::read_to_string(repo.join("fix.txt")).unwrap(), "fixed\n");
    assert_eq!(rev(repo, "vfix^{}"), rev(repo, "main"));
    assert!(
        git_output(repo, &["merge-base", "--is-ancestor", &fix, "develop"])
            .status
            .success()
    );
    assert!(!exists(repo, "hotfix/fix"));
    assert_eq!(rev(&worktree, "HEAD"), fix);
    assert!(
        destination
            .git_flow_inputs(&CancellationToken::new())
            .unwrap()
            .state_files
            .own_operation
            .is_some()
    );
    assert!(
        source
            .git_flow_inputs(&CancellationToken::new())
            .unwrap()
            .state_files
            .own_operation
            .is_none()
    );
}

#[test]
fn a_new_edit_in_the_target_worktree_blocks_finish_before_moving_any_ref() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    let base = rev(repo, "develop");
    let feature = rev(&worktree, "HEAD");
    let source = open(&worktree);
    let (options, plan) = preview(source.as_ref(), "feature/x", |_| {});
    let confirmed = plan.unwrap();
    fs::write(repo.join("a.txt"), "unsaved\n").unwrap();
    let (_, dirty) = preview(source.as_ref(), "feature/x", |_| {});
    assert_eq!(
        dirty,
        Err(vec![FlowBlocker::BranchWorktreeDirty {
            branch: "develop".to_owned(),
            worktree: PathBuf::from(git_stdout(repo, &["rev-parse", "--show-toplevel"]).trim()),
        }])
    );
    let result = execute(
        source.as_ref(),
        &FlowOptions::Finish(options),
        &confirmed,
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert!(matches!(
        result.unwrap_err().kind(),
        ErrorKind::GitFlow(FlowRefusal::Blocked(_))
    ));
    assert_eq!(rev(repo, "develop"), base);
    assert_eq!(rev(&worktree, "HEAD"), feature);
    assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "unsaved\n");
    assert_eq!(listed_worktrees(repo), 2);
}

#[test]
fn finish_in_the_target_tab_preserves_a_newly_paused_source_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    let base = rev(repo, "develop");
    let (options, plan) = preview(open(&worktree).as_ref(), "feature/x", |_| {});
    let git_dir = PathBuf::from(git_stdout(&worktree, &["rev-parse", "--absolute-git-dir"]).trim());
    let state = git_dir.join(".gitflow/MERGE_BASE");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(&state, "develop\n").unwrap();
    assert!(snapshot(&worktree).paused.is_some());
    let result = execute(
        open(repo).as_ref(),
        &FlowOptions::Finish(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert!(result.is_err());
    assert_eq!(rev(repo, "develop"), base);
    assert_eq!(head_branch(&worktree), "feature/x");
    assert!(state.exists());
}

#[test]
fn removing_only_the_worktree_keeps_the_branch_and_recorded_base() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    let original = rev(repo, "feature/x");

    completed(finish(repo, "feature/x", |options| {
        options.delete_branch = false
    }));

    assert!(!worktree.exists());
    assert_eq!(rev(repo, "feature/x"), original);
    assert_eq!(
        config_value(repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("develop")
    );
    assert_eq!(
        config_value(repo, "gitflow.worktree.feature/x.managed"),
        None
    );
    assert!(removed_worktree(repo).is_some());
}

#[test]
fn finish_can_remove_an_unmanaged_worktree_only_when_requested() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, false);
    completed(finish(&worktree, "feature/x", |options| {
        assert!(!options.remove_worktree);
        options.remove_worktree = true;
        options.delete_branch = false;
    }));
    assert!(!worktree.exists());
    assert!(exists(repo, "feature/x"));
}

#[test]
fn deleting_only_the_branch_keeps_even_a_managed_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    let original = rev(repo, "feature/x");
    completed(finish(&worktree, "feature/x", |options| {
        options.remove_worktree = false;
    }));
    assert_eq!(rev(&worktree, "HEAD"), original);
    assert!(
        !git_output(&worktree, &["symbolic-ref", "-q", "HEAD"])
            .status
            .success()
    );
    assert!(!exists(repo, "feature/x"));
}

fn paused_linked_finish(repo: &Path, remove_worktree: bool) -> PathBuf {
    conflicting_feature(repo);
    run_git(repo, &["checkout", "-q", "develop"]);
    let worktree = repo.parent().unwrap().join("topic");
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "feature/x",
        ],
    );
    run_git(
        repo,
        &["config", "gitflow.worktree.feature/x.managed", "true"],
    );
    stopped_at_conflicts(finish(&worktree, "feature/x", |options| {
        options.remove_worktree = remove_worktree;
    }));
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    assert!(snapshot(&worktree).paused.is_none());
    fs::write(repo.join("a.txt"), "resolved\n").unwrap();
    run_git(repo, &["add", "a.txt"]);
    worktree
}

#[test]
fn continue_reports_the_worktree_it_removed_or_detached_after_a_conflict() {
    for remove in [true, false] {
        let fixture = fixture();
        let repo = &fixture.repo;
        let worktree = paused_linked_finish(repo, remove);
        let path = PathBuf::from(git_stdout(&worktree, &["rev-parse", "--show-toplevel"]).trim());
        let outcome = continue_operation(
            open(repo).as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new(),
        )
        .unwrap();
        let expected = if remove {
            WorktreeCleanup::Removed(path)
        } else {
            WorktreeCleanup::Detached(path)
        };
        assert_eq!(outcome.worktree_cleanup(), Some(&expected));
        assert_eq!(worktree.exists(), !remove);
        assert!(!exists(repo, "feature/x"));
    }
}

#[test]
fn continue_never_removes_a_worktree_that_switched_branches_during_a_conflict() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = paused_linked_finish(repo, true);
    run_git(&worktree, &["checkout", "-qb", "unrelated"]);
    let result = continue_operation(
        open(repo).as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert_eq!(head_branch(&worktree), "unrelated");
    assert!(exists(repo, "feature/x"));
    assert!(result.is_err());
}

#[test]
fn continue_leaves_a_branch_with_new_commits_checked_out_and_intact() {
    for remove in [false, true] {
        let fixture = fixture();
        let repo = &fixture.repo;
        let worktree = paused_linked_finish(repo, remove);
        commit(&worktree, "other.txt", "extra\n", "another fix");
        let latest = rev(&worktree, "HEAD");
        let result = continue_operation(
            open(repo).as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new(),
        );
        assert!(result.is_err());
        assert_eq!(head_branch(&worktree), "feature/x");
        assert_eq!(rev(repo, "feature/x"), latest);
    }
}

#[test]
fn a_finish_can_keep_both_the_branch_and_its_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);

    completed(finish(repo, "feature/x", |options| {
        options.delete_branch = false;
        options.remove_worktree = false;
    }));

    assert_eq!(head_branch(&worktree), "feature/x");
    assert_eq!(
        config_value(repo, "gitflow.worktree.feature/x.managed").as_deref(),
        Some("true")
    );
}

#[test]
fn a_dirty_or_busy_branch_worktree_refuses_a_finish() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    fs::write(worktree.join("f1.txt"), "edited\n").unwrap();
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    let canonical = PathBuf::from(git_stdout(&worktree, &["rev-parse", "--show-toplevel"]).trim());
    assert_eq!(
        plan,
        Err(vec![FlowBlocker::BranchWorktreeDirty {
            branch: "feature/x".to_owned(),
            worktree: canonical.clone(),
        }])
    );

    run_git(&worktree, &["checkout", "-q", "--", "f1.txt"]);
    run_git(repo, &["branch", "-q", "other", "develop"]);
    run_git(repo, &["checkout", "-q", "other"]);
    commit(repo, "f1.txt", "other\n", "other f1");
    run_git(repo, &["checkout", "-q", "develop"]);
    assert!(
        !git_output(&worktree, &["merge", "-q", "other"])
            .status
            .success()
    );
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    assert_eq!(
        plan,
        Err(vec![
            FlowBlocker::BranchWorktreeDirty {
                branch: "feature/x".to_owned(),
                worktree: canonical.clone(),
            },
            FlowBlocker::BranchWorktreeBusy {
                branch: "feature/x".to_owned(),
                worktree: canonical,
                operation: GitOperation::Merge,
            },
        ])
    );
}

#[test]
fn rebase_first_is_refused_when_the_branch_has_its_own_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let worktree = feature_in_its_own_worktree(repo, true);
    commit(repo, "d.txt", "develop\n", "develop moves on");
    let canonical = PathBuf::from(git_stdout(&worktree, &["rev-parse", "--show-toplevel"]).trim());

    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |options| {
        options.rebase_first = true;
    });
    assert_eq!(
        plan,
        Err(vec![FlowBlocker::RebaseInOtherWorktree {
            branch: "feature/x".to_owned(),
            worktree: canonical,
        }])
    );
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |options| {
        options.rebase_first = false;
    });
    assert!(plan.is_ok());
}

#[test]
fn abort_beside_the_branch_worktree_leaves_the_branch_checked_out_there() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    run_git(repo, &["checkout", "-q", "develop"]);
    let worktree = repo.parent().unwrap().join("feature-x");
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "feature/x",
        ],
    );
    let develop = rev(repo, "develop");

    stopped_at_conflicts(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    }));
    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(head_branch(repo), "develop");
    assert_eq!(head_branch(&worktree), "feature/x");
    assert_eq!(snapshot(repo).paused, None);
}
