use crate::git_cli::{git_stdout, run_git};
use crate::git_flow_finish::{
    commit, conflicting_feature, fixture, open, preview, read_config, rev, topic,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::facts::gather;
use gitcomet_core::git_flow::finish::MergeMethod;
use gitcomet_core::git_flow::integrate::IntegrateOptions;
use gitcomet_core::git_flow::plan::{FlowOptions, FlowPlan, FlowStep, StartOptions};
use gitcomet_core::git_flow::preflight::{CheckAction, FlowPrediction, MergeInput, plan_checks};
use gitcomet_core::git_flow::update::{UpdateMethod, UpdateOptions, update_fetch};
use gitcomet_core::services::CancellationToken;
use std::fs;
use std::path::{Path, PathBuf};

fn predict(repo: &Path, plan: &FlowPlan) -> Vec<FlowPrediction> {
    open(repo)
        .git_flow_preflight(&plan_checks(plan), &CancellationToken::new())
        .unwrap()
}

fn conflict(file: &str) -> FlowPrediction {
    FlowPrediction::Conflicts {
        paths: vec![PathBuf::from(file)],
        commit: None,
    }
}

fn snapshot(repo: &Path) -> (String, String, String, Vec<u8>, String) {
    (
        git_stdout(repo, &["symbolic-ref", "HEAD"]),
        git_stdout(repo, &["show-ref"]),
        git_stdout(repo, &["count-objects", "-v"]),
        fs::read(repo.join(".git/index")).unwrap(),
        git_stdout(repo, &["status", "--porcelain"]),
    )
}

#[test]
fn hotfix_checks_the_future_tag_against_every_destination_without_changing_the_repo() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "a.txt", "develop\n", "develop edits");
    topic(repo, "release/2", "main", &[("patch.txt", "release\n")]);
    topic(repo, "hotfix/1", "main", &[("patch.txt", "hotfix\n")]);
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "a.txt", "main\n", "main edits");
    run_git(repo, &["checkout", "-q", "hotfix/1"]);
    let (_, plan) = preview(open(repo).as_ref(), "hotfix/1", |_| {});
    let before = snapshot(repo);
    assert_eq!(
        predict(repo, &plan.unwrap()),
        [
            FlowPrediction::Clean,
            conflict("a.txt"),
            conflict("patch.txt")
        ]
    );
    assert_eq!(snapshot(repo), before);
    assert!(!repo.join(".git/gitcomet/flow-operation.json").exists());
    assert!(!repo.join(".git/MERGE_HEAD").exists());

    let (_, plan) = preview(open(repo).as_ref(), "hotfix/1", |options| {
        options.update_from_branch = true;
        options.update.retain(|name| name == "develop");
    });
    assert_eq!(
        predict(repo, &plan.unwrap()),
        [FlowPrediction::Clean, FlowPrediction::Clean]
    );
}

#[test]
fn a_conflict_defers_only_checks_that_need_the_resolution() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "hotfix/1", "main", &[("a.txt", "hotfix\n")]);
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "a.txt", "main\n", "main edits");
    for method in [MergeMethod::MergeCommit, MergeMethod::Squash] {
        let (_, plan) = preview(open(repo).as_ref(), "hotfix/1", |options| {
            options.method = method
        });
        assert_eq!(
            predict(repo, &plan.unwrap()),
            [conflict("a.txt"), FlowPrediction::DependsOnResolution]
        );
    }
    let (_, plan) = preview(open(repo).as_ref(), "hotfix/1", |options| {
        options.update_from_branch = true;
    });
    assert_eq!(
        predict(repo, &plan.unwrap()),
        [conflict("a.txt"), FlowPrediction::Clean]
    );
}

#[test]
fn rebase_checks_individual_commits_even_if_the_final_merge_is_clean() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    let first = rev(repo, "feature/x");
    run_git(repo, &["checkout", "-q", "feature/x"]);
    commit(repo, "a.txt", "base\n", "undo the conflicting edit");
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    assert_eq!(predict(repo, &plan.unwrap()), [FlowPrediction::Clean]);
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |options| {
        options.rebase_first = true
    });
    let before = snapshot(repo);
    assert_eq!(
        predict(repo, &plan.unwrap()),
        [
            FlowPrediction::Conflicts {
                paths: vec![PathBuf::from("a.txt")],
                commit: Some(CommitId(first.into())),
            },
            FlowPrediction::DependsOnResolution,
        ]
    );
    assert_eq!(snapshot(repo), before);
}

#[test]
fn update_checks_new_remote_commits_without_advancing_the_local_parent() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let local_parent = rev(repo, "develop");
    topic(
        repo,
        "feature/x",
        "develop",
        &[("new.txt", "first\n"), ("a.txt", "topic\n")],
    );
    let conflicting_commit = rev(repo, "HEAD");
    topic(repo, "publish", "develop", &[("a.txt", "upstream\n")]);
    run_git(repo, &["push", "-q", "origin", "HEAD:develop"]);
    run_git(repo, &["checkout", "-q", "feature/x"]);
    run_git(repo, &["update-ref", "-d", "refs/remotes/origin/develop"]);
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let topic = config
        .topics
        .iter()
        .find(|topic| topic.id == "feature")
        .unwrap();
    let fetch = update_fetch(&config, topic, "feature/x", "develop", Some(&[])).unwrap();
    opened
        .fetch_refspecs_with_output(&fetch.remote, &fetch.refspecs)
        .unwrap();
    assert_eq!(rev(repo, "origin/develop"), rev(repo, "publish"));
    let before = snapshot(repo);
    for method in [UpdateMethod::Merge, UpdateMethod::Rebase] {
        let options = FlowOptions::Update(UpdateOptions {
            method,
            ..UpdateOptions::defaults(&config, topic, "feature/x")
        });
        let facts = gather(
            opened.as_ref(),
            &config,
            &options.facts_request(),
            &CancellationToken::new(),
        )
        .unwrap();
        let plan = options.plan(&config, &facts).unwrap();
        assert!(matches!(
            plan.steps.first(),
            Some(FlowStep::FastForward { .. })
        ));
        assert_eq!(
            predict(repo, &plan),
            [
                FlowPrediction::Clean,
                FlowPrediction::Conflicts {
                    paths: vec!["a.txt".into()],
                    commit: (method == UpdateMethod::Rebase)
                        .then(|| CommitId(conflicting_commit.clone().into())),
                }
            ]
        );
    }
    assert_eq!(rev(repo, "develop"), local_parent);
    assert_eq!(snapshot(repo), before);
}

#[test]
fn start_previews_a_taken_worktree_folder_without_touching_its_contents() {
    let fixture = fixture();
    let repo = &fixture.repo;
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let feature = config
        .topics
        .iter()
        .find(|topic| topic.id == "feature")
        .unwrap();
    let options = FlowOptions::Start(StartOptions {
        worktree: true,
        ..StartOptions::new(feature, "sample")
    });
    let facts = gather(
        opened.as_ref(),
        &config,
        &options.facts_request(),
        &CancellationToken::new(),
    )
    .unwrap();
    let mut plan = options.plan(&config, &facts).unwrap();
    let dir = repo.with_file_name("taken");
    *plan
        .steps
        .iter_mut()
        .find_map(FlowStep::new_worktree_mut)
        .unwrap() = dir.clone();
    assert_eq!(predict(repo, &plan), [FlowPrediction::Clean]);
    assert!(!dir.exists());
    fs::create_dir(&dir).unwrap();
    assert_eq!(predict(repo, &plan), [FlowPrediction::Clean]);
    fs::write(dir.join("notes.txt"), "keep").unwrap();
    assert!(
        matches!(predict(repo, &plan).as_slice(), [FlowPrediction::Unavailable(message)]
        if message.contains("taken") && message.contains("already exists"))
    );
    assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "keep");
    assert!(!dir.join(".git").exists());
}

#[test]
fn a_fast_forward_checks_only_the_checkout_it_will_change() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "publish", "develop", &[("new.txt", "upstream\n")]);
    run_git(repo, &["push", "-q", "origin", "HEAD:develop"]);
    let linked = repo.with_file_name("linked");
    run_git(
        repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "develop"],
    );
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let feature = config
        .topics
        .iter()
        .find(|topic| topic.id == "feature")
        .unwrap();
    let options = FlowOptions::Start(StartOptions::new(feature, "test"));
    let facts = gather(
        opened.as_ref(),
        &config,
        &options.facts_request(),
        &CancellationToken::new(),
    )
    .unwrap();
    let plan = options.plan(&config, &facts).unwrap();
    assert!(matches!(
        plan.steps.first(),
        Some(FlowStep::FastForward { .. })
    ));
    fs::write(repo.join("unrelated"), "keep me").unwrap();
    assert_eq!(predict(repo, &plan), [FlowPrediction::Clean]);
    let marker = git_stdout(
        &linked,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "MERGE_HEAD",
        ],
    );
    fs::write(marker.trim(), rev(repo, "publish")).unwrap();
    assert!(
        matches!(predict(repo, &plan).as_slice(), [FlowPrediction::Unavailable(message)]
        if message.contains("linked") && message.contains("Git operation"))
    );
    fs::remove_file(marker.trim()).unwrap();
    for file in ["new.txt", "a.txt"] {
        fs::write(linked.join(file), "unsaved").unwrap();
        let before = rev(&linked, "HEAD");
        let predictions = predict(repo, &plan);
        assert!(
            matches!(predictions.as_slice(), [FlowPrediction::Unavailable(message)]
            if message.contains("linked") && message.contains("changes")),
            "{predictions:?}"
        );
        assert_eq!(rev(&linked, "HEAD"), before);
        assert_eq!(fs::read_to_string(linked.join(file)).unwrap(), "unsaved");
        fs::remove_file(linked.join(file)).unwrap();
    }
}

#[test]
fn integrate_predicts_a_conflict_before_creating_a_tag_or_pushing() {
    let fixture = fixture();
    let repo = &fixture.repo;
    commit(repo, "a.txt", "main\n", "main work");
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "a.txt", "develop\n", "develop work");
    let opened = open(repo);
    let config = read_config(opened.as_ref());
    let options = FlowOptions::Integrate(IntegrateOptions {
        tag: Some("test-integration".into()),
        push: true,
        ..IntegrateOptions::new("develop")
    });
    let facts = gather(
        opened.as_ref(),
        &config,
        &options.facts_request(),
        &CancellationToken::new(),
    )
    .unwrap();
    let plan = options.plan(&config, &facts).unwrap();
    let before = snapshot(repo);
    let remote = git_stdout(&fixture.remote, &["show-ref"]);
    assert_eq!(
        predict(repo, &plan),
        [conflict("a.txt"), FlowPrediction::DependsOnResolution]
    );
    assert_eq!(snapshot(repo), before);
    assert_eq!(git_stdout(&fixture.remote, &["show-ref"]), remote);
}

#[test]
fn fast_forward_only_and_incomplete_checks_never_look_clean() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("a.txt", "topic\n")]);
    topic(repo, "advanced", "develop", &[("b.txt", "upstream\n")]);
    run_git(repo, &["push", "-q", "origin", "HEAD:develop"]);
    run_git(repo, &["checkout", "-q", "feature/x"]);
    let opened = open(repo);
    let (_, plan) = preview(opened.as_ref(), "feature/x", |options| {
        options.method = MergeMethod::FastForwardOnly
    });
    let plan = plan.unwrap();
    assert_eq!(
        predict(repo, &plan),
        [FlowPrediction::Clean, FlowPrediction::CannotFastForward]
    );
    let mut checks = plan_checks(&plan);
    let CheckAction::Merge { source, .. } = &mut checks[1].action else {
        panic!("expected a merge after fast-forwarding develop");
    };
    *source = MergeInput::Commit(CommitId("f".repeat(40).into()));
    assert!(matches!(
        &opened
            .git_flow_preflight(&checks, &CancellationToken::new())
            .unwrap()[..],
        [FlowPrediction::Clean, FlowPrediction::Unavailable(_)]
    ));
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let error = opened.git_flow_preflight(&checks, &cancelled).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
}

#[test]
fn a_merge_respects_the_destination_branches_attributes_in_a_linked_worktree() {
    let fixture = fixture();
    let repo = &fixture.repo;
    conflicting_feature(repo);
    let linked = repo.with_file_name("linked");
    run_git(
        repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "develop"],
    );
    commit(
        &linked,
        ".gitattributes",
        "a.txt merge=union\n",
        "use union on develop",
    );
    let (_, plan) = preview(open(repo).as_ref(), "feature/x", |_| {});
    let before = snapshot(repo);
    assert_eq!(predict(repo, &plan.unwrap()), [FlowPrediction::Clean]);
    assert_eq!(snapshot(repo), before);
    assert!(git_stdout(&linked, &["status", "--porcelain"]).is_empty());
}
