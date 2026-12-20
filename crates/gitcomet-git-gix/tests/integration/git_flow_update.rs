//! Updating a topic branch from its parent and integrating base branches end
//! to end, with conflicts and drift, and the branch keys Rename and Delete
//! keep.

use crate::git_cli::run_git;
use crate::git_flow_finish::{
    Fixture, clean, commit, completed, config_value, continued, exists, fixture, head_branch, open,
    parents, paused, read_config, refusal, rev, snapshot, stopped_at_conflicts, subject, topic,
};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::git_flow::branch_keys::{clear_branch_keys, move_branch_keys};
use gitcomet_core::git_flow::facts::{FactsRequest, gather};
use gitcomet_core::git_flow::integrate::{IntegrateOptions, integrate_plan};
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowOptions, FlowPlan};
use gitcomet_core::git_flow::record::FlowPause;
use gitcomet_core::git_flow::run::{
    FlowOutcome, FlowRefusal, PAUSED_AT_CONFLICTS, abort_operation, execute,
};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::git_flow::update::{UpdateMethod, UpdateOptions, update_plan};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use std::fs;
use std::path::Path;

type Preview<T> = (T, std::result::Result<FlowPlan, Vec<FlowBlocker>>);

fn preview_update(
    repo: &dyn GitRepository,
    branch: &str,
    method: UpdateMethod,
) -> Preview<UpdateOptions> {
    let config = read_config(repo);
    let type_id = branch.split('/').next().unwrap();
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    let options = UpdateOptions {
        method,
        ..UpdateOptions::defaults(&config, topic, branch)
    };
    let facts = gather(
        repo,
        &config,
        &options.facts_request(),
        &CancellationToken::new(),
    )
    .unwrap();
    let plan = update_plan(&config, &facts, &options);
    (options, plan)
}

/// A stopped merge or rebase, reported with Continue and Abort.
fn paused_at_conflicts(outcome: Result<FlowOutcome>) {
    match outcome {
        Err(error) => assert!(
            matches!(
                error.kind(),
                ErrorKind::Git(failure)
                    if failure.detail().is_some_and(|detail| detail.starts_with(PAUSED_AT_CONFLICTS))
            ),
            "{error}"
        ),
        Ok(outcome) => panic!("expected a conflict, got {outcome:?}"),
    }
}

fn update(repo: &Path, branch: &str, method: UpdateMethod) -> Result<FlowOutcome> {
    let opened = open(repo);
    let (options, plan) = preview_update(opened.as_ref(), branch, method);
    execute(
        opened.as_ref(),
        &FlowOptions::Update(options),
        &plan.expect("the plan has no blockers"),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
}

/// `feature/x` with one commit, then `develop` moved on by another.
fn feature_behind_develop(repo: &Path, develop_file: &str) {
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, develop_file, "develop\n", "develop work");
    run_git(repo, &["checkout", "-q", "main"]);
}

#[test]
fn update_merges_the_parent_into_the_branch_and_checks_it_out() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature_behind_develop(repo, "d.txt");
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

    completed(update(repo, "feature/x", UpdateMethod::Merge));

    assert_eq!(parents(repo, "feature/x"), [tip, develop.clone()]);
    assert_eq!(
        subject(repo, "feature/x"),
        "Merge branch 'develop' into feature/x"
    );
    assert_eq!(head_branch(repo), "feature/x");
    assert_eq!(rev(repo, "develop"), develop);
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn update_rebases_the_branch_onto_its_parent() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature_behind_develop(repo, "d.txt");
    let develop = rev(repo, "develop");

    completed(update(repo, "feature/x", UpdateMethod::Rebase));

    assert_eq!(parents(repo, "feature/x"), [develop]);
    assert_eq!(subject(repo, "feature/x"), "feature/x 0");
    assert_eq!(head_branch(repo), "feature/x");
}

#[test]
fn update_uses_the_recorded_local_base_even_when_its_name_looks_like_a_full_ref() {
    for method in [UpdateMethod::Merge, UpdateMethod::Rebase] {
        let fixture = fixture();
        let repo = &fixture.repo;
        topic(repo, "feature/x", "develop", &[("f.txt", "feature\n")]);
        let base = "refs/heads/team";
        run_git(repo, &["checkout", "-q", "-b", base, "develop"]);
        commit(repo, "base.txt", "team\n", "team work");
        let tip = rev(repo, "HEAD");
        run_git(repo, &["config", "gitflow.branch.feature/x.base", base]);

        completed(update(repo, "feature/x", method));

        assert_eq!(parents(repo, "feature/x").last(), Some(&tip), "{method:?}");
    }
}

#[test]
fn a_branch_with_everything_from_its_parent_is_up_to_date() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    let (_, plan) = preview_update(open(repo).as_ref(), "feature/x", UpdateMethod::Merge);
    assert_eq!(
        plan,
        Err(vec![FlowBlocker::UpToDate {
            branch: "feature/x".to_owned(),
            parent: "develop".to_owned(),
        }])
    );
}

#[test]
fn a_conflicting_update_pauses_then_continue_completes_it_or_abort_puts_it_back() {
    for (method, pause) in [
        (UpdateMethod::Merge, FlowPause::Merge),
        (UpdateMethod::Rebase, FlowPause::Rebase),
    ] {
        for resolve in [true, false] {
            let fixture = fixture();
            let repo = &fixture.repo;
            topic(repo, "feature/x", "develop", &[("a.txt", "feature\n")]);
            run_git(repo, &["checkout", "-q", "develop"]);
            commit(repo, "a.txt", "develop\n", "develop edit");
            let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

            paused_at_conflicts(update(repo, "feature/x", method));
            assert_eq!(paused(repo), Some(pause), "{method:?}");

            if resolve {
                fs::write(repo.join("a.txt"), "resolved\n").unwrap();
                run_git(repo, &["add", "a.txt"]);
                continued(repo);
                let expected_parents = match method {
                    UpdateMethod::Merge => vec![tip.clone(), develop.clone()],
                    UpdateMethod::Rebase => vec![develop.clone()],
                };
                assert_eq!(parents(repo, "feature/x"), expected_parents, "{method:?}");
                assert_eq!(
                    fs::read_to_string(repo.join("a.txt")).unwrap(),
                    "resolved\n"
                );
            } else {
                abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();
                assert_eq!(rev(repo, "feature/x"), tip, "{method:?}");
                assert!(!repo.join(".git/MERGE_HEAD").exists());
                assert!(!repo.join(".git/rebase-merge").exists());
            }
            assert_eq!(rev(repo, "develop"), develop);
            assert_eq!(head_branch(repo), "feature/x");
            assert!(clean(repo));
            assert_eq!(snapshot(repo).paused, None, "{method:?} {resolve}");
        }
    }
}

#[test]
fn an_update_stops_before_any_change_when_the_branch_moved_after_the_preview() {
    let fixture = fixture();
    let repo = &fixture.repo;
    feature_behind_develop(repo, "d.txt");
    run_git(repo, &["checkout", "-q", "feature/x"]);
    let opened = open(repo);
    let (options, plan) = preview_update(opened.as_ref(), "feature/x", UpdateMethod::Merge);
    commit(repo, "f2.txt", "2\n", "after the preview");
    let (tip, develop) = (rev(repo, "feature/x"), rev(repo, "develop"));

    let error = execute(
        opened.as_ref(),
        &FlowOptions::Update(options),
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
    assert_eq!(
        opened
            .git_flow_inputs(&CancellationToken::new())
            .unwrap()
            .state_files
            .own_operation,
        None
    );
}

/// A GitLab flow clone of a bare `origin`: `production`, `staging` and
/// `main`, each published, plus `review`, a second child of `staging` that
/// takes its updates.
fn gitlab_fixture() -> Fixture {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["branch", "-q", "production", "main"]);
    let mut config = FlowPreset::GitLabFlow.config("production");
    let mut review = config
        .bases
        .iter()
        .find(|base| base.name == "main")
        .cloned()
        .unwrap();
    review.name = "review".to_owned();
    review.auto_update = true;
    config.bases.push(review);
    run_git(repo, &["config", "--remove-section", "gitflow"]);
    run_git(repo, &["branch", "-q", "-D", "develop"]);
    save_settings(open(repo).as_ref(), &config, &CancellationToken::new()).unwrap();
    run_git(
        repo,
        &[
            "push",
            "-q",
            "-u",
            "origin",
            "production",
            "staging",
            "review",
        ],
    );
    fixture
}

fn preview_integrate(
    repo: &dyn GitRepository,
    branch: &str,
    change: impl FnOnce(&mut IntegrateOptions),
) -> Preview<IntegrateOptions> {
    let config = read_config(repo);
    let mut options = IntegrateOptions::new(branch);
    change(&mut options);
    let facts = gather(
        repo,
        &config,
        &FactsRequest::for_branch(branch),
        &CancellationToken::new(),
    )
    .unwrap();
    let plan = integrate_plan(&config, &facts, &options);
    (options, plan)
}

fn integrate(
    repo: &Path,
    branch: &str,
    change: impl FnOnce(&mut IntegrateOptions),
) -> Result<FlowOutcome> {
    let opened = open(repo);
    let (options, plan) = preview_integrate(opened.as_ref(), branch, change);
    execute(
        opened.as_ref(),
        &FlowOptions::Integrate(options),
        &plan.expect("the plan has no blockers"),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
}

fn remote_rev(fixture: &Fixture, branch: &str) -> String {
    rev(&fixture.remote, branch)
}

#[test]
fn gitlab_flow_integrates_main_and_review_into_staging_then_staging_into_production() {
    let fixture = gitlab_fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "m.txt", "main work\n", "main work");
    let main = rev(repo, "main");

    completed(integrate(repo, "main", |options| {
        options.tag = Some("rc1".to_owned());
        options.push = true;
    }));

    let staging = rev(repo, "staging");
    assert_eq!(parents(repo, "staging")[1], main);
    assert_eq!(subject(repo, "staging"), "Merge branch 'main' into staging");
    assert_eq!(rev(repo, "rc1^{commit}"), staging);
    assert_eq!(parents(repo, "review")[1], staging);
    assert_eq!(subject(repo, "review"), "Merge tag 'rc1' into review");
    assert_eq!(head_branch(repo), "main");
    assert_eq!(rev(repo, "main"), main);
    assert_eq!(remote_rev(&fixture, "staging"), staging);
    assert_eq!(remote_rev(&fixture, "review"), rev(repo, "review"));
    assert_eq!(remote_rev(&fixture, "rc1^{commit}"), staging);

    run_git(repo, &["checkout", "-q", "review"]);
    commit(repo, "r.txt", "review work\n", "review work");
    let review = rev(repo, "review");
    completed(integrate(repo, "review", |_| {}));

    let staging = rev(repo, "staging");
    assert_eq!(parents(repo, "staging")[1], review);
    assert_eq!(parents(repo, "review"), [review, staging.clone()]);
    assert_eq!(
        subject(repo, "review"),
        "Merge branch 'staging' into review"
    );
    assert_eq!(head_branch(repo), "review");

    completed(integrate(repo, "staging", |_| {}));

    assert_eq!(parents(repo, "production")[1], staging);
    assert_eq!(
        subject(repo, "production"),
        "Merge branch 'staging' into production"
    );
    assert_eq!(head_branch(repo), "staging");
    assert_eq!(rev(repo, "staging"), staging);
    assert!(exists(repo, "refs/heads/main"));
    assert_ne!(remote_rev(&fixture, "production"), rev(repo, "production"));
}

#[test]
fn classic_develop_integrates_into_main_then_takes_main_back() {
    let fixture = fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "develop"]);
    commit(repo, "d.txt", "develop work\n", "develop work");
    let develop = rev(repo, "develop");

    completed(integrate(repo, "develop", |options| options.push = true));

    let main = rev(repo, "main");
    assert_eq!(parents(repo, "main")[1], develop);
    assert_eq!(parents(repo, "develop"), [develop, main.clone()]);
    assert_eq!(subject(repo, "develop"), "Merge branch 'main' into develop");
    assert_eq!(head_branch(repo), "develop");
    assert_eq!(remote_rev(&fixture, "main"), main);
    assert_eq!(remote_rev(&fixture, "develop"), rev(repo, "develop"));
}

#[test]
fn an_integrate_stops_before_any_change_when_the_branch_moved_after_the_preview() {
    let fixture = gitlab_fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "m.txt", "main work\n", "main work");
    let opened = open(repo);
    let (options, plan) = preview_integrate(opened.as_ref(), "main", |_| {});
    commit(repo, "m2.txt", "more\n", "after the preview");
    let (main, staging) = (rev(repo, "main"), rev(repo, "staging"));

    let error = execute(
        opened.as_ref(),
        &FlowOptions::Integrate(options),
        &plan.unwrap(),
        SubmodulePushGuard::Check,
        &CancellationToken::new(),
    )
    .unwrap_err();

    assert_eq!(refusal(error), FlowRefusal::PlanChanged);
    assert_eq!((rev(repo, "main"), rev(repo, "staging")), (main, staging));
    assert_eq!(head_branch(repo), "main");
}

#[test]
fn abort_of_a_conflicting_integrate_puts_the_parent_back_and_lands_on_the_branch() {
    let fixture = gitlab_fixture();
    let repo = &fixture.repo;
    run_git(repo, &["checkout", "-q", "staging"]);
    commit(repo, "a.txt", "staging\n", "staging edit");
    run_git(repo, &["checkout", "-q", "main"]);
    commit(repo, "a.txt", "main\n", "main edit");
    let (main, staging) = (rev(repo, "main"), rev(repo, "staging"));

    stopped_at_conflicts(integrate(repo, "main", |_| {}));
    assert_eq!(paused(repo), Some(FlowPause::Merge));
    abort_operation(open(repo).as_ref(), &CancellationToken::new()).unwrap();

    assert_eq!((rev(repo, "main"), rev(repo, "staging")), (main, staging));
    assert_eq!(head_branch(repo), "main");
    assert!(clean(repo));
    assert_eq!(snapshot(repo).paused, None);
}

#[test]
fn renaming_a_branch_moves_its_keys_and_deleting_one_clears_them() {
    let fixture = fixture();
    let repo = &fixture.repo;
    topic(repo, "feature/x", "develop", &[("f1.txt", "1\n")]);
    run_git(
        repo,
        &["config", "gitflow.worktree.feature/x.managed", "true"],
    );
    run_git(repo, &["checkout", "-q", "develop"]);
    let opened = open(repo);
    let token = CancellationToken::new();

    opened.rename_branch("feature/x", "feature/y").unwrap();
    move_branch_keys(opened.as_ref(), "feature/x", "feature/y", &token).unwrap();

    let key = |name: &str| config_value(repo, &format!("gitflow.{name}"));
    assert_eq!(key("branch.feature/x.base"), None);
    assert_eq!(key("worktree.feature/x.managed"), None);
    assert_eq!(key("branch.feature/y.base").as_deref(), Some("develop"));
    assert_eq!(key("worktree.feature/y.managed").as_deref(), Some("true"));

    opened.delete_branch_force("feature/y").unwrap();
    clear_branch_keys(opened.as_ref(), &["feature/y"], &token).unwrap();

    assert_eq!(key("branch.feature/y.base"), None);
    assert_eq!(key("worktree.feature/y.managed"), None);
    assert_eq!(
        config_value(repo, "gitflow.branch.develop.parent"),
        Some("main".to_owned())
    );
}
