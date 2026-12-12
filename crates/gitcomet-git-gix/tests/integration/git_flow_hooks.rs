//! Git Flow's hooks end to end: AVH's arguments and git-flow-next's
//! environment, a failing pre-hook that stops the command before any change,
//! and post-hooks that run however the command ends. Nothing here is
//! Unix-only, so Windows CI runs each script through Git for Windows' `sh`.

use crate::git_cli::run_git;
use crate::git_flow_finish::{
    commit, completed, conflicting_feature, continued, exists, finish, fixture, open, paused,
    read_config, refusal, rev, snapshot, stopped_at_conflicts, topic,
};
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::finish::MergeMethod;
use gitcomet_core::git_flow::plan::{FlowOptions, StartOptions, start_plan};
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{FlowOutcome, FlowRefusal, execute};
use gitcomet_core::git_flow::update::{UpdateOptions, update_plan};
use gitcomet_core::services::{CancellationToken, CommandOutput, Result};
use gitcomet_core::test_support::script::{install_hook, write_executable};
use std::fs;
use std::path::Path;

/// Logs its name, arguments and Git Flow's variables, then says its name.
const LOG_SCRIPT: &str = "#!/bin/sh\n\
    name=$(basename \"$0\")\n\
    printf '%s %s|%s|%s|%s|%s|%s|%s|%s\\n' \"$name\" \"$*\" \"$BRANCH\" \"$BRANCH_NAME\" \
    \"$BRANCH_TYPE\" \"$BASE_BRANCH\" \"$ORIGIN\" \"${VERSION-}\" \"${EXIT_CODE-}\" \
    >> .git/flow-hooks.log\n\
    echo \"said by $name\"\n";

/// Says the command's exit code, then fails.
const POST_SCRIPT: &str = "#!/bin/sh\necho \"exit code $EXIT_CODE\"\nexit 7\n";

fn log_hooks(repo: &Path, names: &[&str]) {
    for name in names {
        install_hook(repo, name, LOG_SCRIPT);
    }
}

fn hook_log(repo: &Path) -> Vec<String> {
    fs::read_to_string(repo.join(".git/flow-hooks.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn start(repo: &Path, type_id: &str, name: &str) -> Result<FlowOutcome> {
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    let options = StartOptions::new(topic, name);
    let token = CancellationToken::new();
    let facts = gather(opened.as_ref(), &config, &options.facts_request(), &token).unwrap();
    let plan = start_plan(&config, &facts, &options).unwrap();
    execute(opened.as_ref(), &FlowOptions::Start(options), &plan, &token)
}

fn update(repo: &Path, branch: &str) -> Result<FlowOutcome> {
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let topic = config.topics.iter().find(|t| t.id == "feature").unwrap();
    let options = UpdateOptions::defaults(&config, topic, branch);
    let token = CancellationToken::new();
    let facts = gather(opened.as_ref(), &config, &options.facts_request(), &token).unwrap();
    let plan = update_plan(&config, &facts, &options).unwrap();
    execute(
        opened.as_ref(),
        &FlowOptions::Update(options),
        &plan,
        &token,
    )
}

fn says(output: &CommandOutput, hook: &str) -> bool {
    output.stdout.contains(&format!("Run {hook}"))
        && output.stdout.contains(&format!("said by {hook}"))
}

#[test]
fn start_hooks_get_the_short_name_origin_branch_and_base() {
    let fixture = fixture();
    let repo = &fixture.repo;
    log_hooks(repo, &["pre-flow-feature-start", "post-flow-feature-start"]);

    let output = completed(start(repo, "feature", "login"));

    assert_eq!(
        hook_log(repo),
        [
            "pre-flow-feature-start login origin feature/login develop\
             |feature/login|login|feature|develop|origin||",
            "post-flow-feature-start login origin feature/login develop\
             |feature/login|login|feature|develop|origin||0",
        ]
    );
    assert!(says(&output, "pre-flow-feature-start"), "{}", output.stdout);
    assert!(
        says(&output, "post-flow-feature-start"),
        "{}",
        output.stdout
    );
}

#[test]
fn finish_hooks_of_a_release_get_the_tag_name_and_the_version() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.0", "develop", &[("r.txt", "1\n")]);
    log_hooks(
        repo,
        &["pre-flow-release-finish", "post-flow-release-finish"],
    );

    completed(finish(repo, "release/1.0", |_| {}));

    assert_eq!(
        hook_log(repo),
        [
            "pre-flow-release-finish v1.0 origin release/1.0\
             |release/1.0|1.0|release|main|origin|1.0|",
            "post-flow-release-finish v1.0 origin release/1.0\
             |release/1.0|1.0|release|main|origin|1.0|0",
        ]
    );
}

#[test]
fn update_hooks_get_the_parent_as_the_base() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d.txt", "1\n", "develop work");
    log_hooks(repo, &["pre-flow-feature-update"]);

    completed(update(repo, "feature/x"));

    assert_eq!(
        hook_log(repo),
        ["pre-flow-feature-update x origin feature/x develop|feature/x|x|feature|develop|origin||"]
    );
}

#[test]
fn a_failing_pre_hook_stops_the_command_before_anything_changes() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    let develop = rev(repo, "develop");
    let feature = rev(repo, "feature/x");
    install_hook(
        repo,
        "pre-flow-feature-finish",
        "#!/bin/sh\necho 'not today'\nexit 3\n",
    );
    log_hooks(repo, &["post-flow-feature-finish"]);

    let error = finish(repo, "feature/x", |_| {}).unwrap_err();

    assert_eq!(
        refusal(error),
        FlowRefusal::HookFailed {
            hook: "pre-flow-feature-finish".to_owned(),
            exit_code: Some(3),
            output: "not today".to_owned(),
        }
    );
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(rev(repo, "feature/x"), feature);
    assert_eq!(snapshot(repo).paused, None);
    assert!(
        open(repo)
            .git_flow_inputs(&CancellationToken::new())
            .unwrap()
            .state_files
            .own_operation
            .is_none()
    );
    assert_eq!(hook_log(repo), Vec::<String>::new());

    install_hook(repo, "pre-flow-feature-start", "#!/bin/sh\nexit 1\n");
    assert!(start(repo, "feature", "login").is_err());
    assert!(!exists(repo, "refs/heads/feature/login"));
}

#[test]
fn a_post_hook_runs_after_a_failed_push_and_its_own_failure_is_ignored() {
    let fixture = fixture();
    let repo = &fixture.repo;
    write_executable(
        &fixture.remote.join("hooks/pre-receive"),
        "#!/bin/sh\nexit 1\n",
    );
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    install_hook(repo, "post-flow-feature-finish", POST_SCRIPT);

    let outcome = finish(repo, "feature/x", |options| options.push = true).unwrap();
    let FlowOutcome::PushFailed { local, .. } = outcome else {
        panic!("expected the push to fail, got {outcome:?}");
    };
    assert!(local.stdout.contains("exit code 1"), "{}", local.stdout);

    let fixture = crate::git_flow_finish::fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/y", "develop", &[("g.txt", "1\n")]);
    install_hook(repo, "post-flow-feature-finish", POST_SCRIPT);
    let output = completed(finish(repo, "feature/y", |_| {}));
    assert!(output.stdout.contains("exit code 0"), "{}", output.stdout);
    assert!(!exists(repo, "refs/heads/feature/y"));
}

#[test]
fn a_post_hook_waits_for_a_command_paused_at_conflicts_to_continue() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    log_hooks(repo, &["post-flow-feature-finish"]);

    stopped_at_conflicts(finish(repo, "feature/x", |options| {
        options.method = MergeMethod::MergeCommit;
    }));
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    assert_eq!(hook_log(repo), Vec::<String>::new());

    fs::write(repo.join("a.txt"), "resolved\n").unwrap();
    run_git(repo, &["add", "a.txt"]);
    continued(repo);

    assert_eq!(hook_log(repo).len(), 1);
    assert!(hook_log(repo)[0].ends_with("|0"), "{:?}", hook_log(repo));
}

#[test]
fn hooks_come_from_gitflow_path_hooks_relative_to_the_worktree_root() {
    let fixture = fixture();
    let repo = &fixture.repo;
    fs::create_dir_all(repo.join(".githooks")).unwrap();
    write_executable(
        &repo.join(".githooks/pre-flow-feature-start"),
        "#!/bin/sh\necho 'team hook'\n",
    );
    install_hook(repo, "pre-flow-feature-start", "#!/bin/sh\nexit 1\n");
    run_git(repo, &["config", "gitflow.path.hooks", ".githooks"]);

    let output = completed(start(repo, "feature", "login"));

    assert!(output.stdout.contains("team hook"), "{}", output.stdout);
}

#[cfg(unix)]
#[test]
fn a_hook_that_is_not_executable_is_skipped() {
    let fixture = fixture();
    let repo = &fixture.repo;
    fs::write(
        repo.join(".git/hooks/pre-flow-feature-start"),
        "#!/bin/sh\nexit 1\n",
    )
    .unwrap();

    completed(start(repo, "feature", "login"));

    assert!(exists(repo, "refs/heads/feature/login"));
}
