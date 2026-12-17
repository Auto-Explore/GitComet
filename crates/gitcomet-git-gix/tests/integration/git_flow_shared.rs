//! The committed `.gitflow` end to end: what "Use the team's settings"
//! copies with and without trust in its paths, the stale keys it removes,
//! saving the clone's settings to the file, and the automatic copy.

use crate::git_cli::run_git;
use crate::git_flow_finish::{config_value, fixture, open, snapshot};
use gitcomet_core::git_flow::inputs::{ConfigEntry, SharedFlowFile};
use gitcomet_core::git_flow::shared::{save_shared_file, use_shared_settings};
use gitcomet_core::services::CancellationToken;
use std::fs;
use std::path::Path;

const TEAM_FILE: &str = "[gitflow \"prefix\"]\n\
    \tfeature = feat/\n\
    [gitflow \"path\"]\n\
    \thooks = .githooks\n\
    [gitflow]\n\
    \tworktreePath = ../trees/{{ branch }}\n\
    [gitflow \"release.finish\"]\n\
    \tmessagefile = notes.txt\n\
    \tpush = true\n\
    [gitflow \"shared\"]\n\
    \ttrustHooks = true\n";

fn use_team(repo: &Path, trust: bool) {
    use_shared_settings(open(repo).as_ref(), trust, &CancellationToken::new()).unwrap();
}

#[test]
fn the_team_settings_copy_no_path_from_gitflow_without_trust() {
    let fixture = fixture();
    let repo = &fixture.repo;
    fs::write(repo.join(".gitflow"), TEAM_FILE).unwrap();

    use_team(repo, false);

    assert_eq!(
        config_value(repo, "gitflow.prefix.feature").as_deref(),
        Some("feat/")
    );
    assert_eq!(
        config_value(repo, "gitflow.release.finish.push").as_deref(),
        Some("true")
    );
    for key in [
        "gitflow.path.hooks",
        "gitflow.worktreePath",
        "gitflow.release.finish.messagefile",
        "gitflow.shared.trustHooks",
    ] {
        assert_eq!(config_value(repo, key), None, "{key}");
    }

    use_team(repo, true);

    assert_eq!(
        config_value(repo, "gitflow.path.hooks").as_deref(),
        Some(".githooks")
    );
    assert_eq!(
        config_value(repo, "gitflow.worktreePath").as_deref(),
        Some("../trees/{{ branch }}")
    );
    assert_eq!(
        config_value(repo, "gitflow.release.finish.messagefile").as_deref(),
        Some("notes.txt")
    );
    assert_eq!(
        config_value(repo, "gitflow.shared.trustHooks").as_deref(),
        Some("true")
    );
}

#[test]
fn the_team_settings_remove_shared_keys_the_file_no_longer_has() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["config", "gitflow.origin", "upstream"]);
    run_git(
        repo,
        &["config", "gitflow.branch.feature/x.base", "develop"],
    );
    let develop_type = config_value(repo, "gitflow.branch.develop.type");
    fs::write(
        repo.join(".gitflow"),
        "[gitflow \"branch.develop\"]\n\ttype = base\n",
    )
    .unwrap();

    use_team(repo, false);

    assert_eq!(config_value(repo, "gitflow.origin"), None);
    assert_eq!(config_value(repo, "gitflow.branch.main.type"), None);
    assert_eq!(
        config_value(repo, "gitflow.branch.develop.type"),
        develop_type
    );
    assert_eq!(
        config_value(repo, "gitflow.branch.feature/x.base").as_deref(),
        Some("develop")
    );
    assert!(snapshot(repo).shared.unwrap().differences.is_empty());
}

#[test]
fn saving_writes_the_clone_shared_keys_to_gitflow() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["config", "gitflow.path.hooks", ".githooks"]);
    run_git(
        repo,
        &["config", "gitflow.branch.feature/x.base", "develop"],
    );

    save_shared_file(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    let inputs = open(repo)
        .git_flow_inputs(&CancellationToken::new())
        .unwrap();
    let SharedFlowFile::Present(saved) = &inputs.shared_file else {
        panic!("no .gitflow: {:?}", inputs.shared_file);
    };
    assert!(saved.contains(&ConfigEntry::new("gitflow.version", Some("1.0"))));
    assert!(saved.contains(&ConfigEntry::new(
        "gitflow.branch.feature.prefix",
        Some("feature/")
    )));
    assert!(saved.contains(&ConfigEntry::new("gitflow.path.hooks", Some(".githooks"))));
    assert!(saved.iter().all(|entry| !entry.key.ends_with(".base")));
    assert!(snapshot(repo).shared.unwrap().differences.is_empty());
}

#[test]
fn auto_init_is_asked_only_until_the_clone_has_settings() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join(".gitflow"), TEAM_FILE).unwrap();
    assert_eq!(snapshot(&repo).auto_init, None);
    run_git(&repo, &["config", "gitflow.shared.autoInit", "true"]);

    let opened = snapshot(&repo);
    assert_eq!(opened.auto_init, Some(false));
    let shared = opened.shared.unwrap();
    assert!(shared.config.is_some());
    assert!(
        shared
            .differences
            .iter()
            .any(|difference| difference.key == "gitflow.path.hooks")
    );

    use_team(&repo, false);

    assert_eq!(snapshot(&repo).auto_init, None);
    assert_eq!(config_value(&repo, "gitflow.path.hooks"), None);
}
