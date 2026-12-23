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
