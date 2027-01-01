//! Reading and saving Git Flow settings and state in repositories set up by
//! each tool, and starting Git Flow branches.

use crate::git_cli::{git_output, git_stdout, run_git};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::config::{FlowConfig, FlowSource};
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::inputs::{
    ConfigEntry, ForeignStateFile, GitFlowInputs, SharedFlowFile,
};
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowOptions, FlowPlan, StartOptions, start_plan};
use gitcomet_core::git_flow::run::{FlowRefusal, execute};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    fs::write(repo.join("a.txt"), "a\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "init"]);
}

fn inputs(repo: &Path) -> GitFlowInputs {
    GixBackend
        .open(repo)
        .unwrap()
        .git_flow_inputs(&CancellationToken::new())
        .unwrap()
}

fn entry(key: &str, value: Option<&str>) -> ConfigEntry {
    ConfigEntry::new(key, value)
}

#[test]
fn git_flow_inputs_read_avh_keys() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    append_config(
        &repo,
        &[
            ("gitflow.branch.master", "main"),
            ("gitflow.branch.develop", "develop"),
            ("gitflow.prefix.feature", "feature/"),
            ("gitflow.prefix.versiontag", "v"),
            ("gitflow.feature.finish.no-ff", "true"),
            ("gitflow.branch.feature/x.base", "develop"),
        ],
    );
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(repo.join(".git/config"))
        .unwrap();
    std::io::Write::write_all(&mut config, b"[gitflow]\n\tmulti-hotfix\n").unwrap();

    let inputs = inputs(&repo);
    assert_eq!(
        inputs.config,
        [
            entry("gitflow.branch.master", Some("main")),
            entry("gitflow.branch.develop", Some("develop")),
            entry("gitflow.prefix.feature", Some("feature/")),
            entry("gitflow.prefix.versiontag", Some("v")),
            entry("gitflow.feature.finish.no-ff", Some("true")),
            entry("gitflow.branch.feature/x.base", Some("develop")),
            entry("gitflow.multi-hotfix", None),
        ]
    );
    let parsed = FlowConfig::parse(&inputs.config);
    assert_eq!(parsed.problems, []);
    let config = parsed.config.unwrap();
    assert_eq!(config.source, FlowSource::Avh);
    assert!(config.multi_hotfix);
    assert_eq!(config.topics[2].tag_prefix, "v");
}

#[test]
fn git_flow_inputs_read_git_flow_next_keys() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    append_config(
        &repo,
        &[
            ("gitflow.version", "1.0"),
            ("gitflow.branch.main.type", "base"),
            ("gitflow.branch.develop.type", "base"),
            ("gitflow.branch.develop.parent", "main"),
            ("gitflow.branch.develop.autoUpdate", "true"),
            ("gitflow.branch.feature.type", "topic"),
            ("gitflow.branch.feature.parent", "develop"),
            ("gitflow.branch.feature.startPoint", "develop"),
            ("gitflow.branch.feature.prefix", "feature/"),
            ("gitflow.branch.release.v2.type", "topic"),
            ("gitflow.branch.release.v2.parent", "main"),
            ("gitflow.branch.release.v2.prefix", "release/v2/"),
            ("gitflow.worktreePath", "../wt/{{ branch }}"),
            ("core.hooksPath", "/srv/hooks"),
        ],
    );

    let inputs = inputs(&repo);
    assert!(
        inputs
            .config
            .contains(&entry("gitflow.branch.feature.startpoint", Some("develop")))
    );
    assert_eq!(inputs.core_hooks_path.as_deref(), Some("/srv/hooks"));
    let parsed = FlowConfig::parse(&inputs.config);
    assert_eq!(parsed.problems, []);
    let config = parsed.config.unwrap();
    assert_eq!(config.source, FlowSource::Next);
    assert!(config.bases[1].auto_update);
    assert_eq!(
        config
            .topics
            .iter()
            .map(|topic| (topic.id.as_str(), topic.start_point.as_str()))
            .collect::<Vec<_>>(),
        [("feature", "develop"), ("release.v2", "main")]
    );
    assert_eq!(config.worktree_path.as_deref(), Some("../wt/{{ branch }}"));
}

#[test]
fn git_flow_inputs_follow_config_changes_on_an_open_repository() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let opened = GixBackend.open(&repo).unwrap();
    let cancellation = CancellationToken::new();
    assert_eq!(opened.git_flow_inputs(&cancellation).unwrap().config, []);

    run_git(&repo, &["config", "gitflow.prefix.feature", "f/"]);
    assert_eq!(
        opened.git_flow_inputs(&cancellation).unwrap().config,
        [entry("gitflow.prefix.feature", Some("f/"))]
    );
}

#[test]
fn git_flow_inputs_read_the_shared_file() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    assert_eq!(inputs(&repo).shared_file, SharedFlowFile::Absent);

    fs::write(
        repo.join(".gitflow"),
        "[gitflow \"branch.main\"]\n\ttype = base\n[core]\n\tbare = false\n[gitflow]\n\tversion = 1.0\n",
    )
    .unwrap();
    assert_eq!(
        inputs(&repo).shared_file,
        SharedFlowFile::Present(vec![
            entry("gitflow.branch.main.type", Some("base")),
            entry("gitflow.version", Some("1.0")),
        ])
    );
    assert_eq!(inputs(&repo).config, [], "the file is not git config");

    fs::write(repo.join(".gitflow"), "[gitflow\n").unwrap();
    assert!(matches!(
        inputs(&repo).shared_file,
        SharedFlowFile::Unreadable(_)
    ));
}

fn git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(git_stdout(worktree, &["rev-parse", "--absolute-git-dir"]).trim())
}

fn write_state(git_dir: &Path, relative: &str, contents: &str) {
    let path = git_dir.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn git_flow_inputs_read_state_files_from_each_worktree_alone() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("repo");
    init_repo(&main);
    let linked = dir.path().join("linked");
    run_git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    let own = format!(
        "{}/flow-operation.json",
        gitcomet_core::identity::current().directory_name()
    );
    write_state(&git_dir(&main), ".gitflow/MERGE_BASE", "develop\n");
    write_state(&git_dir(&linked), "gitflow/state/merge.json", "{}");
    write_state(&git_dir(&linked), &own, "{\"kind\":\"finish\"}");

    let main_files = inputs(&main).state_files;
    assert_eq!(
        main_files.avh_merge_base.as_deref(),
        Some(&b"develop\n"[..])
    );
    assert_eq!(main_files.next_merge, None);
    assert_eq!(main_files.own_operation, None);

    let linked_files = inputs(&linked).state_files;
    assert_eq!(linked_files.avh_merge_base, None);
    assert_eq!(linked_files.next_merge.as_deref(), Some(&b"{}"[..]));
    assert_eq!(
        linked_files.own_operation.as_deref(),
        Some(&b"{\"kind\":\"finish\"}"[..])
    );
}

#[test]
fn stored_operation_records_and_cleared_foreign_state_stay_in_their_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("repo");
    init_repo(&main);
    let linked = dir.path().join("linked");
    run_git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    write_state(&git_dir(&main), ".gitflow/MERGE_BASE", "develop\n");
    write_state(&git_dir(&linked), ".gitflow/MERGE_BASE", "develop\n");
    write_state(&git_dir(&linked), "gitflow/state/merge.json", "{}");
    let opened = GixBackend.open(&linked).unwrap();

    opened.store_git_flow_operation(Some("first")).unwrap();
    opened.store_git_flow_operation(Some("second")).unwrap();
    opened
        .clear_foreign_git_flow_state(&ForeignStateFile::ALL)
        .unwrap();
    opened
        .clear_foreign_git_flow_state(&ForeignStateFile::ALL)
        .unwrap();

    let linked_files = inputs(&linked).state_files;
    assert_eq!(linked_files.own_operation.as_deref(), Some(&b"second"[..]));
    assert_eq!(
        (linked_files.next_merge, linked_files.avh_merge_base),
        (None, None)
    );
    let main_files = inputs(&main).state_files;
    assert_eq!(main_files.own_operation, None);
    assert!(main_files.avh_merge_base.is_some());

    opened.store_git_flow_operation(None).unwrap();
    opened.store_git_flow_operation(None).unwrap();
    assert_eq!(inputs(&linked).state_files.own_operation, None);
}

#[cfg(windows)]
#[test]
fn a_reader_can_finish_before_git_flow_replaces_its_operation_record() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    let opened = GixBackend.open(repo).unwrap();
    opened.store_git_flow_operation(Some("first")).unwrap();
    let state = repo
        .join(".git")
        .join(gitcomet_core::identity::current().directory_name());
    let record = state.join("flow-operation.json");
    // Let other readers see the old record, but withhold FILE_SHARE_DELETE
    // until the writer has staged its replacement.
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(&record)
        .unwrap();
    let staging_file = || {
        fs::read_dir(&state).unwrap().flatten().find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(gitcomet_core::path_utils::SAVE_STAGING_PREFIX)
        })
    };
    std::thread::scope(|scope| {
        let save = scope.spawn(|| opened.store_git_flow_operation(Some("second")));
        while !save.is_finished() {
            if let Some(entry) = staging_file()
                && fs::read(entry.path()).is_ok_and(|bytes| bytes == b"second")
            {
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(fs::read(&record).unwrap(), b"first");
        drop(reader);
        save.join()
            .unwrap()
            .expect("replace after the reader closes");
    });
    assert_eq!(fs::read(&record).unwrap(), b"second");
    assert!(staging_file().is_none());
}

#[test]
fn commit_ancestry_and_divergence_compare_any_two_commits() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let base = rev(&repo, "HEAD");
    run_git(&repo, &["checkout", "-q", "-b", "side"]);
    for name in ["s1", "s2"] {
        fs::write(repo.join(name), name).unwrap();
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-qm", name]);
    }
    run_git(&repo, &["checkout", "-q", "main"]);
    fs::write(repo.join("m1"), "m1").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "m1"]);
    let id = |revision: &str| gitcomet_core::domain::CommitId(rev(&repo, revision).into());
    let opened = GixBackend.open(&repo).unwrap();
    let cancellation = CancellationToken::new();

    assert!(opened.commit_is_ancestor(&id(&base), &id("side")).unwrap());
    assert!(opened.commit_is_ancestor(&id("side"), &id("side")).unwrap());
    assert!(!opened.commit_is_ancestor(&id("side"), &id("main")).unwrap());
    assert_eq!(
        opened
            .ref_divergence(&id("side"), &id("main"), &cancellation)
            .unwrap(),
        gitcomet_core::domain::UpstreamDivergence {
            ahead: 2,
            behind: 1
        }
    );
    assert_eq!(
        opened
            .ref_divergence(&id(&base), &id("main"), &cancellation)
            .unwrap(),
        gitcomet_core::domain::UpstreamDivergence {
            ahead: 0,
            behind: 1
        }
    );
    cancellation.cancel();
    assert!(matches!(
        opened
            .ref_divergence(&id("side"), &id("main"), &cancellation)
            .unwrap_err()
            .kind(),
        ErrorKind::Cancelled
    ));
}

fn save(repo: &Path, config: &FlowConfig) -> gitcomet_core::services::Result<()> {
    let opened = GixBackend.open(repo).unwrap();
    save_settings(opened.as_ref(), config, &CancellationToken::new()).map(|_| ())
}

fn read_back(repo: &Path) -> FlowConfig {
    let parsed = FlowConfig::parse(&inputs(repo).config);
    assert_eq!(parsed.problems, []);
    parsed.config.expect("configured")
}

fn config_value(repo: &Path, key: &str) -> Option<String> {
    let output = git_output(repo, &["config", "--get", key]);
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    })
}

#[test]
fn save_settings_round_trips_and_writes_keys_every_tool_reads() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let mut config = FlowPreset::Classic.config("main");
    config.topics[0].prefix = "feat/".to_owned();
    for topic in config.topics.iter_mut().filter(|topic| topic.tag) {
        topic.tag_prefix = "v".to_owned();
    }

    save(&repo, &config).unwrap();

    assert_eq!(read_back(&repo), config);
    for (key, expected) in [
        ("gitflow.version", "1.0"),
        ("gitflow.initialized", "true"),
        ("gitflow.branch.feature.prefix", "feat/"),
        ("gitflow.branch.release.startpoint", "develop"),
        ("gitflow.branch.master", "main"),
        ("gitflow.prefix.feature", "feat/"),
        ("gitflow.prefix.versiontag", "v"),
    ] {
        assert_eq!(config_value(&repo, key).as_deref(), Some(expected), "{key}");
    }
    assert_eq!(
        git_stdout(&repo, &["rev-parse", "develop"]),
        git_stdout(&repo, &["rev-parse", "main"])
    );
}

#[test]
fn save_settings_replaces_avh_keys_when_the_shape_is_not_classic() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    append_config(
        &repo,
        &[
            ("gitflow.branch.master", "main"),
            ("gitflow.branch.develop", "develop"),
            ("gitflow.prefix.feature", "feature/"),
            ("gitflow.feature.finish.no-ff", "true"),
        ],
    );
    let config = FlowPreset::GitHubFlow.config("main");

    save(&repo, &config).unwrap();

    let saved = read_back(&repo);
    assert_eq!((saved.bases, saved.topics), (config.bases, config.topics));
    assert_eq!(config_value(&repo, "gitflow.branch.master"), None);
    assert_eq!(config_value(&repo, "gitflow.prefix.feature"), None);
    assert_eq!(
        config_value(&repo, "gitflow.feature.finish.no-ff").as_deref(),
        Some("true")
    );
}

#[test]
fn save_settings_creates_missing_base_branches_from_the_remote_copy() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    run_git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/repo.git",
        ],
    );
    fs::write(repo.join("b.txt"), "b\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "develop work"]);
    run_git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
    );
    run_git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);

    save(&repo, &FlowPreset::Classic.config("main")).unwrap();

    assert_eq!(
        git_stdout(&repo, &["rev-parse", "develop"]),
        git_stdout(&repo, &["rev-parse", "origin/develop"])
    );
    assert_eq!(
        git_stdout(&repo, &["rev-parse", "--abbrev-ref", "develop@{upstream}"]).trim(),
        "origin/develop"
    );
}

#[test]
fn save_settings_without_a_production_branch_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);

    let error = save(&repo, &FlowPreset::Classic.config("trunk")).unwrap_err();

    assert!(error.to_string().contains("trunk"), "{error}");
    assert_eq!(config_value(&repo, "gitflow.version"), None);
    assert!(
        !git_output(&repo, &["rev-parse", "--verify", "-q", "develop"])
            .status
            .success()
    );
}

/// A classic Git Flow repository whose `develop` tracks `origin/develop`,
/// faked with a remote-tracking ref, and a `v1.0.0` tag on `main`.
fn start_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    init_repo(&repo);
    run_git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/repo.git",
        ],
    );
    run_git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
    );
    run_git(&repo, &["tag", "v1.0.0"]);
    save(&repo, &FlowPreset::Classic.config("main")).unwrap();
    run_git(&repo, &["checkout", "-q", "develop"]);
    fs::write(repo.join("d.txt"), "d\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "develop work"]);
    run_git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
    );
    repo
}

fn start_options(type_id: &str, name: &str, start_point: Option<&str>) -> StartOptions {
    let config = FlowPreset::Classic.config("main");
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    let mut options = StartOptions::new(topic, name);
    if let Some(start_point) = start_point {
        options.start_point = start_point.to_owned();
    }
    options
}

/// The plan the dialog would preview, read from the repository as it is now.
fn preview(repo: &Path, options: &StartOptions) -> FlowPlan {
    let opened = GixBackend.open(repo).unwrap();
    let cancellation = CancellationToken::new();
    let config = read_back(repo);
    let facts = gather(
        opened.as_ref(),
        &config,
        &options.facts_request(),
        &cancellation,
    )
    .unwrap();
    start_plan(&config, &facts, options).unwrap()
}

fn run_start(
    repo: &Path,
    options: StartOptions,
    confirmed: &FlowPlan,
) -> gitcomet_core::services::Result<()> {
    let opened = GixBackend.open(repo).unwrap();
    execute(
        opened.as_ref(),
        &FlowOptions::Start(options),
        confirmed,
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .map(|_| ())
}

fn start(repo: &Path, options: StartOptions) {
    let plan = preview(repo, &options);
    run_start(repo, options, &plan).unwrap();
}

fn head_branch(repo: &Path) -> String {
    git_stdout(repo, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned()
}

fn rev(repo: &Path, revision: &str) -> String {
    git_stdout(repo, &["rev-parse", revision]).trim().to_owned()
}

#[test]
fn start_preserves_an_uncommitted_merge_in_the_current_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let options = start_options("feature", "x", None);
    let plan = preview(&repo, &options);
    run_git(&repo, &["checkout", "-q", "main"]);
    run_git(&repo, &["merge", "--no-ff", "--no-commit", "develop"]);
    let merge = rev(&repo, "MERGE_HEAD");
    let result = run_start(&repo, options, &plan);
    assert!(result.is_err(), "{result:?}");
    assert_eq!(rev(&repo, "MERGE_HEAD"), merge);
    assert_eq!(head_branch(&repo), "main");
    assert!(
        !git_output(&repo, &["show-ref", "--verify", "refs/heads/feature/x"])
            .status
            .success()
    );
    assert_eq!(config_value(&repo, "gitflow.branch.feature/x.base"), None);
}

#[test]
fn start_checks_for_a_merge_even_when_its_message_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let options = start_options("feature", "x", None);
    let plan = preview(&repo, &options);
    run_git(&repo, &["checkout", "-q", "main"]);
    run_git(&repo, &["merge", "--no-ff", "--no-commit", "develop"]);
    fs::remove_file(repo.join(".git/MERGE_MSG")).unwrap();
    assert!(run_start(&repo, options, &plan).is_err());
    assert_eq!(rev(&repo, "MERGE_HEAD"), rev(&repo, "develop"));
}

#[test]
fn resuming_start_at_record_base_still_checks_the_new_branch() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let options = start_options("feature", "x", None);
    let plan = preview(&repo, &options);
    let mut record = gitcomet_core::git_flow::record::FlowOperationRecord::new(plan, vec![]);
    record.next_step = record
        .plan
        .steps
        .iter()
        .position(|step| {
            matches!(
                step,
                gitcomet_core::git_flow::plan::FlowStep::RecordBase { .. }
            )
        })
        .unwrap();
    run_git(&repo, &["branch", "feature/x", "main"]);
    let opened = GixBackend.open(&repo).unwrap();
    opened
        .store_git_flow_operation(Some(&record.to_json().unwrap()))
        .unwrap();
    assert!(
        gitcomet_core::git_flow::run::continue_operation(
            opened.as_ref(),
            SubmodulePushGuard::Check,
            &CancellationToken::new()
        )
        .is_err()
    );
    assert_eq!(config_value(&repo, "gitflow.branch.feature/x.base"), None);
}

#[test]
fn start_prefers_a_local_branch_to_a_tag_with_the_same_name() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    run_git(&repo, &["tag", "develop", "main"]);
    start(&repo, start_options("feature", "x", Some("develop")));
    assert_eq!(rev(&repo, "HEAD"), rev(&repo, "refs/heads/develop"));
    assert_ne!(rev(&repo, "HEAD"), rev(&repo, "refs/tags/develop"));
}

#[test]
fn start_resolves_an_explicit_tag_even_with_a_branch_named_after_its_ref() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    run_git(&repo, &["tag", "source", "main"]);
    run_git(&repo, &["branch", "refs/tags/source", "develop"]);
    start(
        &repo,
        start_options("feature", "x", Some("refs/tags/source")),
    );
    assert_eq!(rev(&repo, "HEAD"), rev(&repo, "main"));
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("develop")
    );
}

#[test]
fn start_records_an_explicit_heads_ref_as_a_short_branch_name() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    run_git(&repo, &["branch", "feature/base", "main"]);
    start(
        &repo,
        start_options("feature", "x", Some("refs/heads/feature/base")),
    );
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("feature/base")
    );
    assert_eq!(rev(&repo, "HEAD"), rev(&repo, "feature/base"));
}

#[test]
fn a_failed_start_does_not_adopt_an_unrelated_branch_on_continue() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let options = start_options("feature", "x", None);
    let plan = preview(&repo, &options);
    let refs = repo.join(".git/refs/heads/feature");
    fs::create_dir_all(&refs).unwrap();
    let lock = refs.join("x.lock");
    fs::write(&lock, "").unwrap();
    assert!(run_start(&repo, options, &plan).is_err());
    fs::remove_file(lock).unwrap();
    run_git(&repo, &["branch", "feature/x", "main"]);
    let opened = GixBackend.open(&repo).unwrap();
    let result = gitcomet_core::git_flow::run::continue_operation(
        opened.as_ref(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    );
    assert!(matches!(
        result.unwrap_err().kind(),
        ErrorKind::GitFlow(FlowRefusal::PlanChanged)
    ));
    assert_eq!(head_branch(&repo), "develop");
    assert_eq!(config_value(&repo, "gitflow.branch.feature/x.base"), None);
}

#[test]
fn save_settings_keeps_the_selected_remote() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let mut config = FlowPreset::Classic.config("main");
    config.remote = "upstream".into();
    save(&repo, &config).unwrap();
    assert_eq!(read_back(&repo).remote, "upstream");
}

#[test]
fn an_unreadable_team_file_does_not_block_local_key_maintenance() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    fs::create_dir(repo.join(".gitflow")).unwrap();
    run_git(&repo, &["config", "gitflow.branch.old.base", "develop"]);
    let opened = GixBackend.open(&repo).unwrap();
    gitcomet_core::git_flow::branch_keys::move_branch_keys(
        opened.as_ref(),
        "old",
        "new",
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(
        config_value(&repo, "gitflow.branch.new.base").as_deref(),
        Some("develop")
    );
    assert!(matches!(
        inputs(&repo).shared_file,
        SharedFlowFile::Unreadable(_)
    ));
}

#[test]
fn a_force_rename_clears_the_overwritten_branches_keys() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    run_git(&repo, &["branch", "ordinary", "main"]);
    run_git(&repo, &["branch", "feature/x", "develop"]);
    run_git(
        &repo,
        &["config", "gitflow.branch.feature/x.base", "custom"],
    );
    run_git(
        &repo,
        &["config", "gitflow.worktree.feature/x.managed", "true"],
    );
    let opened = GixBackend.open(&repo).unwrap();
    opened.rename_branch_force("ordinary", "feature/x").unwrap();
    gitcomet_core::git_flow::branch_keys::move_branch_keys(
        opened.as_ref(),
        "ordinary",
        "feature/x",
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(config_value(&repo, "gitflow.branch.feature/x.base"), None);
    assert_eq!(
        config_value(&repo, "gitflow.worktree.feature/x.managed"),
        None
    );
}

#[test]
fn start_from_a_branch_creates_checks_out_and_records_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());

    start(&repo, start_options("feature", "ui/login form", None));

    assert_eq!(head_branch(&repo), "feature/ui/login-form");
    assert_eq!(rev(&repo, "feature/ui/login-form"), rev(&repo, "develop"));
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/ui/login-form.base").as_deref(),
        Some("develop")
    );
}

#[test]
fn start_in_a_new_worktree_creates_it_at_the_default_path_and_marks_it_managed() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    fs::write(repo.join("d.txt"), "uncommitted\n").unwrap();
    let options = StartOptions {
        worktree: true,
        ..start_options("feature", "login", None)
    };

    start(&repo, options);

    let worktree = dir.path().join("repo-worktrees/feature/login");
    assert_eq!(head_branch(&worktree), "feature/login");
    assert_eq!(rev(&worktree, "HEAD"), rev(&repo, "develop"));
    assert_eq!(head_branch(&repo), "develop");
    assert_eq!(
        fs::read_to_string(repo.join("d.txt")).unwrap(),
        "uncommitted\n"
    );
    assert_eq!(
        config_value(&repo, "gitflow.worktree.feature/login.managed").as_deref(),
        Some("true")
    );
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/login.base").as_deref(),
        Some("develop")
    );
}

#[test]
fn start_in_a_new_worktree_follows_the_path_template_from_a_linked_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    run_git(
        &repo,
        &[
            "config",
            "gitflow.worktreePath",
            "trees/{{ topicType }}/{{ branchName }}",
        ],
    );
    let linked = dir.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
            "main",
        ],
    );
    let options = StartOptions {
        worktree: true,
        ..start_options("bugfix", "crash", None)
    };

    start(&linked, options);

    assert_eq!(
        head_branch(&repo.join("trees/bugfix/crash")),
        "bugfix/crash"
    );
}

#[test]
fn start_from_a_tag_or_commit_records_the_type_start_point() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let first = rev(&repo, "main");

    start(&repo, start_options("hotfix", "1.0.1", Some("v1.0.0")));
    assert_eq!(head_branch(&repo), "hotfix/1.0.1");
    assert_eq!(rev(&repo, "hotfix/1.0.1"), first);
    assert_eq!(
        config_value(&repo, "gitflow.branch.hotfix/1.0.1.base").as_deref(),
        Some("main")
    );

    start(&repo, start_options("feature", "old", Some(&first[..12])));
    assert_eq!(rev(&repo, "feature/old"), first);
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/old.base").as_deref(),
        Some("develop")
    );
}

#[test]
fn start_fast_forwards_a_stale_start_branch_to_the_previewed_commit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let newer = git_stdout(
        &repo,
        &[
            "commit-tree",
            "develop^{tree}",
            "-p",
            "develop",
            "-m",
            "remote work",
        ],
    )
    .trim()
    .to_owned();
    run_git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", &newer],
    );

    start(&repo, start_options("feature", "fresh", None));

    assert_eq!(rev(&repo, "develop"), newer);
    assert_eq!(rev(&repo, "feature/fresh"), newer);
    assert_eq!(head_branch(&repo), "feature/fresh");
    assert_eq!(git_stdout(&repo, &["status", "--porcelain"]), "");
}

#[test]
fn start_stops_with_nothing_changed_when_the_start_branch_moved_after_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let options = start_options("feature", "late", None);
    let plan = preview(&repo, &options);
    fs::write(repo.join("e.txt"), "e\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-qm", "after the preview"]);
    let develop = rev(&repo, "develop");

    let error = run_start(&repo, options, &plan).unwrap_err();

    assert!(
        matches!(error.kind(), ErrorKind::GitFlow(FlowRefusal::PlanChanged)),
        "{error}"
    );
    assert_eq!(head_branch(&repo), "develop");
    assert_eq!(rev(&repo, "develop"), develop);
    assert!(
        !git_output(&repo, &["rev-parse", "--verify", "-q", "feature/late"])
            .status
            .success()
    );
    assert_eq!(
        config_value(&repo, "gitflow.branch.feature/late.base"),
        None
    );
}

#[test]
fn start_in_a_taken_worktree_path_stops_before_the_fast_forward() {
    let dir = tempfile::tempdir().unwrap();
    let repo = start_repo(dir.path());
    let develop = rev(&repo, "develop");
    let newer = git_stdout(
        &repo,
        &[
            "commit-tree",
            "develop^{tree}",
            "-p",
            "develop",
            "-m",
            "remote work",
        ],
    )
    .trim()
    .to_owned();
    run_git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", &newer],
    );
    let taken = dir.path().join("repo-worktrees/feature/login");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("notes.txt"), "mine\n").unwrap();
    let options = StartOptions {
        worktree: true,
        ..start_options("feature", "login", None)
    };
    let plan = preview(&repo, &options);

    let error = run_start(&repo, options, &plan).unwrap_err();

    let ErrorKind::GitFlow(FlowRefusal::Blocked(blockers)) = error.kind() else {
        panic!("{error}");
    };
    assert!(
        matches!(blockers.as_slice(), [FlowBlocker::WorktreePathTaken { path }] if path.ends_with("repo-worktrees/feature/login")),
        "{blockers:?}"
    );
    assert_eq!(rev(&repo, "develop"), develop);
    assert!(
        !git_output(&repo, &["rev-parse", "--verify", "-q", "feature/login"])
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(taken.join("notes.txt")).unwrap(),
        "mine\n"
    );
}
