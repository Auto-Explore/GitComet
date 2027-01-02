use super::*;

#[test]
fn report_config_left_behind_when_locked() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    run_git(
        w,
        &[
            "config",
            "branch.topic.description",
            "belongs to the old branch",
        ],
    );
    let rows = list(w);
    fs::write(w.join(".git/config.lock"), "").unwrap();

    let outcomes = clean_up(w, &targets(&rows));

    assert!(!exists(w, "topic"));
    assert_eq!(
        git_stdout(w, &["config", "branch.topic.description"]),
        "belongs to the old branch"
    );
    assert!(
        matches!(outcomes[0].result, BranchCleanupResult::SettingsLeft(_)),
        "{outcomes:?}"
    );
}

#[test]
fn included_upstreams_stay_linked_and_the_failure_is_reported() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    publish(&f, "topic");
    delete_on_server(&f, "topic");
    run_git(w, &["config", "--remove-section", "branch.topic"]);
    run_git(w, &["config", "include.path", "extra"]);
    fs::write(
        w.join(".git/extra"),
        "[branch \"topic\"]\n remote = origin\n merge = refs/heads/topic\n",
    )
    .unwrap();

    let output = open(w).fetch_all(true).unwrap();

    assert_eq!(
        git_stdout(w, &["config", "branch.topic.merge"]),
        "refs/heads/topic"
    );
    assert!(
        !output.stdout.contains("Unlinked deleted upstream branches"),
        "{output:?}"
    );
    assert!(output.stderr.contains("Could not unlink"), "{output:?}");
    assert!(
        !git_output(w, &["config", "branch.topic.gitcometDeletedUpstream"])
            .status
            .success()
    );
}

#[test]
fn a_recreated_branch_keeps_its_new_settings() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let selected = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = committed && grep -q 'refs/heads/topic$'; then
    git -c core.hooksPath=no-hooks branch topic main
    git config branch.topic.description recreated
    git config gitflow.branch.topic.base main
fi
"#,
    );

    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic"), "{outcomes:?}");
    assert_eq!(
        git_stdout(w, &["config", "branch.topic.description"]),
        "recreated"
    );
    assert_eq!(
        git_stdout(w, &["config", "gitflow.branch.topic.base"]),
        "main"
    );
    assert!(matches!(
        outcomes[0].result,
        BranchCleanupResult::SettingsLeft(_)
    ));
}

#[test]
fn pruning_one_upstream_preserves_a_second_merge_destination() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    publish(&f, "topic");
    run_git(
        w,
        &["config", "--add", "branch.topic.merge", "refs/heads/main"],
    );
    delete_on_server(&f, "topic");

    let output = open(w).fetch_all(true).unwrap();

    assert!(output.stderr.contains("Could not unlink"), "{output:?}");
    assert_eq!(
        git_stdout(w, &["config", "--get-all", "branch.topic.merge"]),
        "refs/heads/topic\nrefs/heads/main"
    );
    assert_eq!(git_stdout(w, &["config", "branch.topic.remote"]), "origin");
    assert!(
        !git_output(w, &["config", "branch.topic.gitcometDeletedUpstream"])
            .status
            .success()
    );
}
