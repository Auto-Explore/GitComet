//! Reading Git Flow settings and state from repositories set up by each tool.

use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::git_flow::config::{FlowConfig, FlowSource};
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs, SharedFlowFile};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    gitcomet_core::test_support::git_fixture::append_config(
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
    for (key, value) in [
        ("gitflow.branch.master", "main"),
        ("gitflow.branch.develop", "develop"),
        ("gitflow.prefix.feature", "feature/"),
        ("gitflow.prefix.versiontag", "v"),
        ("gitflow.feature.finish.no-ff", "true"),
        ("gitflow.branch.feature/x.base", "develop"),
    ] {
        run_git(&repo, &["config", key, value]);
    }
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
    for (key, value) in [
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
    ] {
        run_git(&repo, &["config", key, value]);
    }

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
