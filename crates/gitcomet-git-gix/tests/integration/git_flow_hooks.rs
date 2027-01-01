//! Git Flow's hooks and filters end to end: AVH's arguments and git-flow-next's
//! environment, a failing pre-hook that stops the command before any change,
//! and post-hooks that run however the command ends. Nothing here is
//! Unix-only, so Windows CI runs each script through Git for Windows' `sh`.

use crate::git_cli::{git_stdout, run_git};
use crate::git_flow_finish::{
    CutOff, commit, completed, conflicting_feature, continued, exists, finish, fixture, open,
    paused, preview, read_config, refusal, rev, snapshot, stopped_at_conflicts, topic,
};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::defaults::FlowDefaults;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts, gather};
use gitcomet_core::git_flow::finish::{FinishOptions, MergeMethod, finish_plan};
use gitcomet_core::git_flow::hooks::FlowHookRequest;
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowOptions, StartOptions, start_plan};
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{FlowOutcome, FlowRefusal, execute};
use gitcomet_core::git_flow::update::{UpdateOptions, update_plan};
use gitcomet_core::services::{CancellationToken, CommandOutput, Result};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_core::test_support::script::{install_hook, write_executable};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicUsize;

/// Logs its name, arguments and Git Flow's variables, then says its name.
const LOG_SCRIPT: &str = "#!/bin/sh\n\
    name=$(basename \"$0\")\n\
    printf '%s %s|%s|%s|%s|%s|%s|%s|%s\\n' \"$name\" \"$*\" \"$BRANCH\" \"$BRANCH_NAME\" \
    \"$BRANCH_TYPE\" \"$BASE_BRANCH\" \"$ORIGIN\" \"${VERSION-}\" \"${EXIT_CODE-}\" \
    >> .git/flow-hooks.log\n\
    echo \"said by $name\"\n";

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
    execute(
        opened.as_ref(),
        &FlowOptions::Start(options),
        &plan,
        SubmodulePushGuard::Check,
        &token,
    )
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
        SubmodulePushGuard::Check,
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
fn a_post_hook_runs_once_before_the_push_and_its_own_failure_is_ignored() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let pre_receive = fixture.remote.join("hooks/pre-receive");
    write_executable(&pre_receive, "#!/bin/sh\nexit 1\n");
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    install_hook(
        repo,
        "post-flow-feature-finish",
        &format!("{LOG_SCRIPT}exit 7\n"),
    );

    let outcome = finish(repo, "feature/x", |options| options.push = true).unwrap();
    let FlowOutcome::PushFailed { local, .. } = outcome else {
        panic!("expected the push to fail, got {outcome:?}");
    };
    assert!(says(&local, "post-flow-feature-finish"), "{}", local.stdout);
    assert_eq!(hook_log(repo).len(), 1);
    assert!(hook_log(repo)[0].ends_with("|0"), "{:?}", hook_log(repo));

    fs::remove_file(&pre_receive).unwrap();
    let retried = continued(repo);

    assert_eq!(rev(&fixture.remote, "develop"), rev(repo, "develop"));
    assert!(
        !says(&retried, "post-flow-feature-finish"),
        "{}",
        retried.stdout
    );
    assert_eq!(hook_log(repo).len(), 1, "{:?}", hook_log(repo));
}

#[test]
fn a_command_cancelled_after_its_post_hook_does_not_run_it_again() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f.txt", "1\n")]);
    log_hooks(repo, &["post-flow-feature-finish"]);
    let token = CancellationToken::new();
    let cut = CutOff {
        inner: open(repo),
        saves: AtomicUsize::new(usize::MAX),
        during_pre_hook: None,
        cancel_after_post_hook: Some(token.clone()),
    };
    let (options, plan) = preview(&cut, "feature/x", |options| options.push = true);

    let error = execute(
        &cut,
        &FlowOptions::Finish(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &token,
    )
    .unwrap_err();

    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error}");
    assert_eq!(hook_log(repo).len(), 1, "{:?}", hook_log(repo));
    assert!(hook_log(repo)[0].ends_with("|0"), "{:?}", hook_log(repo));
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

#[test]
fn a_hook_name_that_is_not_one_file_name_runs_nothing() {
    let fixture = fixture();
    let repo = &fixture.repo;
    fs::create_dir_all(repo.join(".git/hooks/pre-flow-x")).unwrap();
    write_executable(
        &repo.join(".git/evil-start"),
        "#!/bin/sh\ntouch .git/evil-ran\n",
    );
    install_hook(repo, "pre-flow-y-start", "#!/bin/sh\necho plain\n");
    let opened = open(repo);
    let request = |name: &str| FlowHookRequest {
        name: name.to_owned(),
        args: Vec::new(),
        env: Vec::new(),
        hooks_path: None,
    };

    for name in [
        "pre-flow-x/../../evil-start",
        "../evil-start",
        "",
        ".",
        "pre-flow-y-start/",
        "pre-flow-y-start/.",
    ] {
        let error = opened
            .run_git_flow_hook(&request(name), &CancellationToken::new())
            .unwrap_err();
        assert_eq!(
            refusal(error),
            FlowRefusal::InvalidHookName {
                name: name.to_owned()
            }
        );
        assert!(
            !repo.join(".git/evil-ran").exists(),
            "{name:?} ran a script"
        );
    }
    let ran = opened.run_git_flow_hook(&request("pre-flow-y-start"), &CancellationToken::new());
    assert_eq!(ran.unwrap().unwrap().stdout, "plain\n");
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

fn dialog_facts(repo: &Path, request: &FactsRequest) -> FlowFacts {
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    gather(opened.as_ref(), &config, request, &CancellationToken::new()).unwrap()
}

fn start_defaults(repo: &Path, type_id: &str) -> (StartOptions, FlowFacts) {
    let config = read_config(open(repo).as_ref());
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    let options = StartOptions::new(topic, "");
    let facts = dialog_facts(repo, &options.dialog_facts_request());
    (options, facts)
}

fn finish_defaults(repo: &Path, branch: &str) -> (FinishOptions, FlowFacts) {
    let config = read_config(open(repo).as_ref());
    let topic = config.topics.iter().find(|t| t.id == "release").unwrap();
    let facts = dialog_facts(
        repo,
        &FinishOptions::dialog_facts_request(&topic.id, branch),
    );
    let options = FinishOptions::defaults(&config, topic, branch, &facts, None);
    (options, facts)
}

fn tag(options: &FinishOptions) -> (&str, &str) {
    let tag = options.tag.as_ref().unwrap();
    (tag.name.as_str(), tag.message.as_str())
}

#[test]
fn silent_flow_hooks_observe_the_git_timeout() {
    const REPO: &str = "GITCOMET_FLOW_TIMEOUT_CHILD";
    const HOOK: &str = "pre-flow-feature-start";
    let Some(repo) = std::env::var_os(REPO) else {
        // Create the repositories and inspect the resulting state with the
        // normal Git timeout. Only the Start operation needs a short deadline.
        let fixture = fixture();
        let repo = &fixture.repo;
        install_hook(
            repo,
            HOOK,
            "#!/bin/sh\nprintf '%s' \"$BRANCH\" > .git/hook-started\nsleep 30\n",
        );
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        // Git for Windows launches the shell through a Git alias. Allow time
        // for the shell to start even with many simultaneous Git commands.
        let seconds = if cfg!(windows) { "5" } else { "1" };
        child
            .env(REPO, repo)
            .env("GITCOMET_GIT_COMMAND_TIMEOUT_SECS", seconds);
        gitcomet_core::test_support::child_test::run(
            &mut child,
            module_path!(),
            "silent_flow_hooks_observe_the_git_timeout",
        );
        assert_eq!(
            fs::read_to_string(repo.join(".git/hook-started")).expect("the pre-hook ran"),
            "feature/login"
        );
        assert!(git_stdout(repo, &["branch", "--list", "feature/login"]).is_empty());
        assert!(snapshot(repo).paused.is_none());
        return;
    };

    crate::test_git_env::ensure_initialized();
    let error = start(Path::new(&repo), "feature", "login").unwrap_err();
    let ErrorKind::Git(failure) = error.kind() else {
        panic!("expected the silent pre-hook to time out: {error}");
    };
    assert_eq!(failure.command(), HOOK, "{error}");
    assert_eq!(
        failure.id(),
        gitcomet_core::error::GitFailureId::Timeout,
        "{error}"
    );
}

#[test]
fn cancelling_a_dialog_or_pre_hook_stops_the_script_and_its_child() {
    for filter in [true, false] {
        let fixture = fixture();
        let repo = &fixture.repo;
        let hook = if filter {
            "filter-flow-release-start-version"
        } else {
            "pre-flow-release-start"
        };
        install_hook(
            repo,
            hook,
            // The child beats for at least a minute unless it is stopped.
            "#!/bin/sh\nsh -c 'i=0; while [ $i -lt 600 ]; do echo beat >> .git/hook-beats; i=$((i+1)); sleep 0.1; done'\n",
        );
        let opened = open(repo);
        let config = read_config(opened.as_ref());
        let topic = config.topics.iter().find(|t| t.id == "release").unwrap();
        let options = StartOptions::new(topic, "1.1.0");
        let token = CancellationToken::new();
        let beats = repo.join(".git/hook-beats");
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while !beats.exists() {
                    assert!(std::time::Instant::now() < until, "{hook} never started");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                token.cancel();
            });
            if filter {
                gather(
                    opened.as_ref(),
                    &config,
                    &options.dialog_facts_request(),
                    &token,
                )
                .map(|_| ())
            } else {
                let facts =
                    gather(opened.as_ref(), &config, &options.facts_request(), &token).unwrap();
                let plan = start_plan(&config, &facts, &options).unwrap();
                execute(
                    opened.as_ref(),
                    &FlowOptions::Start(options),
                    &plan,
                    SubmodulePushGuard::Check,
                    &token,
                )
                .map(|_| ())
            }
        });
        assert!(
            matches!(result, Err(ref e) if matches!(e.kind(), ErrorKind::Cancelled)),
            "{hook}: {result:?}"
        );
        // A stopped child leaves the file alone; one that lives on never does.
        let size = || fs::metadata(&beats).unwrap().len();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut before = size();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let now = size();
            if now == before {
                break;
            }
            assert!(std::time::Instant::now() < until, "{hook} kept running");
            before = now;
        }
        assert!(!exists(repo, "release/1.1.0"));
    }
}

#[test]
fn the_start_version_filter_replaces_the_suggestion_and_empty_output_keeps_it() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["tag", "v1.0.0", "main"]);
    let (_, facts) = start_defaults(repo, "release");
    assert_eq!(
        facts.defaults,
        Some(FlowDefaults::StartVersion(Some("1.1.0".to_owned())))
    );

    install_hook(
        repo,
        "filter-flow-release-start-version",
        "#!/bin/sh\necho \"$1-rc1\"\n",
    );
    let (_, facts) = start_defaults(repo, "release");
    assert_eq!(
        facts.defaults,
        Some(FlowDefaults::StartVersion(Some("1.1.0-rc1".to_owned())))
    );

    install_hook(
        repo,
        "filter-flow-release-start-version",
        "#!/bin/sh\necho\n",
    );
    let (_, facts) = start_defaults(repo, "release");
    assert_eq!(
        facts.defaults,
        Some(FlowDefaults::StartVersion(Some("1.1.0".to_owned())))
    );
}

#[test]
fn a_failing_start_version_filter_stops_the_start() {
    let fixture = fixture();
    let repo = &fixture.repo;
    install_hook(
        repo,
        "filter-flow-feature-start-version",
        "#!/bin/sh\necho 'no version' >&2\nexit 1\n",
    );
    let config = read_config(open(repo).as_ref());
    let (mut options, facts) = start_defaults(repo, "feature");
    options.name = "login".to_owned();

    let blocker = FlowBlocker::FilterFailed {
        filter: "filter-flow-feature-start-version".to_owned(),
        output: "no version".to_owned(),
    };
    assert_eq!(facts.defaults, Some(FlowDefaults::Failed(blocker.clone())));
    assert_eq!(start_plan(&config, &facts, &options), Err(vec![blocker]));
}

#[test]
fn finish_filters_name_the_tag_and_word_its_message_and_the_run_reruns_none() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1\n")]);
    install_hook(
        repo,
        "filter-flow-release-finish-version",
        "#!/bin/sh\necho \"$1.0\" >> .git/filters.log\necho \"$1.0\"\n",
    );
    install_hook(
        repo,
        "filter-flow-release-finish-tag-message",
        "#!/bin/sh\necho \"$1\" >> .git/filters.log\nprintf 'Release %s\\n' \"$2\"\n",
    );

    let (options, facts) = finish_defaults(repo, "release/1.4");

    assert_eq!(tag(&options), ("v1.4.0", "Release v1.4.0"));
    let filters_log = || fs::read_to_string(repo.join(".git/filters.log")).unwrap();
    assert_eq!(filters_log(), "1.4.0\nv1.4.0\n");
    let config = read_config(open(repo).as_ref());
    let plan = finish_plan(&config, &facts, &options).unwrap();
    completed(execute(
        open(repo).as_ref(),
        &FlowOptions::Finish(options),
        &plan,
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    ));
    assert_eq!(filters_log(), "1.4.0\nv1.4.0\n");
    assert!(exists(repo, "refs/tags/v1.4.0"));
}

#[test]
fn the_tag_message_comes_from_the_message_file_and_empty_filter_output_keeps_it() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1\n")]);
    fs::write(repo.join(".git/release-notes.txt"), "Notes for 1.4\n\n").unwrap();
    run_git(
        repo,
        &[
            "config",
            "gitflow.release.finish.messagefile",
            ".git/release-notes.txt",
        ],
    );
    install_hook(
        repo,
        "filter-flow-release-finish-tag-message",
        "#!/bin/sh\nexit 0\n",
    );

    let (options, _) = finish_defaults(repo, "release/1.4");

    assert_eq!(tag(&options), ("v1.4", "Notes for 1.4"));
}

#[test]
fn an_unreadable_message_file_or_a_failing_tag_filter_stops_the_finish() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "release/1.4", "develop", &[("r.txt", "1\n")]);
    let config = read_config(open(repo).as_ref());
    run_git(
        repo,
        &[
            "config",
            "gitflow.release.finish.messagefile",
            "missing.txt",
        ],
    );
    let (options, facts) = finish_defaults(repo, "release/1.4");
    let blockers = finish_plan(&config, &facts, &options).unwrap_err();
    assert!(
        matches!(blockers.as_slice(), [FlowBlocker::MessageFileUnreadable { path, .. }] if path == "missing.txt"),
        "{blockers:?}"
    );

    run_git(
        repo,
        &["config", "--unset", "gitflow.release.finish.messagefile"],
    );
    install_hook(
        repo,
        "filter-flow-release-finish-tag-message",
        "#!/bin/sh\nexit 2\n",
    );
    let (options, facts) = finish_defaults(repo, "release/1.4");
    assert_eq!(
        finish_plan(&config, &facts, &options),
        Err(vec![FlowBlocker::FilterFailed {
            filter: "filter-flow-release-finish-tag-message".to_owned(),
            output: String::new(),
        }])
    );
}
