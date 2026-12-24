use super::*;

#[test]
fn a_missing_local_tracking_ref_is_not_a_confirmed_remote_deletion() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    publish(&f, "topic");
    run_git(w, &["branch", "-d", "-r", "origin/topic"]);
    assert!(exists(&f.server, "topic"));

    let rows = list(w);
    let topic = row(&rows, "topic");
    assert_ne!(topic.reason, CleanupReason::RemoteDeleted);
    let outcomes = clean_up(w, &[topic.target()]);
    assert!(!outcomes[0].deleted(), "{outcomes:?}");
    assert!(exists(w, "topic"));
}

#[test]
fn a_republished_branch_loses_its_automatic_selection() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    published_then_pruned(&f, "topic");
    let old = row(&list(w), "topic");
    assert_eq!(old.reason, CleanupReason::RemoteDeleted);
    assert_eq!(old.lost_commits, LostCommits::Counted(0));
    publish(&f, "topic");
    assert_ne!(row(&list(w), "topic").reason, CleanupReason::RemoteDeleted);

    let outcomes = clean_up(w, &[old.target()]);

    assert!(exists(w, "topic"), "{outcomes:?}");
}

#[test]
fn a_replaced_upstream_must_retire_the_old_deletion_marker() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    assert_eq!(names(&list(w)), ["topic"]);
    run_git(w, &["branch", "-q", "-u", "origin/main", "topic"]);
    assert!(list(w).is_empty());
    run_git(w, &["branch", "--unset-upstream", "topic"]);

    let rows = list(w);
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn an_absent_origin_head_must_not_expose_the_default_branch() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["remote", "set-head", "-d", "origin"]);
    run_git(w, &["checkout", "-qb", "feature"]);
    commit(w, "more");
    assert_eq!(
        git_stdout(&f.server, &["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );

    let result = list_cleanup_branches(open(w).as_ref(), now(), &CancellationToken::new());
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("origin") && error.contains("default branch"),
        "{error}"
    );
}

#[test]
fn an_observed_republication_permanently_retires_the_marker() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    published_then_pruned(&f, "topic");
    assert_eq!(row(&list(w), "topic").reason, CleanupReason::RemoteDeleted);
    run_git(w, &["push", "-q", "origin", "topic"]);
    assert_eq!(
        row(&list(w), "topic").reason,
        CleanupReason::MergedInto("main".into())
    );
    run_git(w, &["branch", "-dr", "origin/topic"]);

    assert_eq!(
        row(&list(w), "topic").reason,
        CleanupReason::MergedInto("main".into())
    );
}

#[test]
fn copying_a_branch_cannot_copy_its_deletion_authorization() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    published_then_pruned(&f, "topic");
    run_git(w, &["branch", "-c", "topic", "copy"]);

    let rows = list(w);

    assert_eq!(row(&rows, "topic").reason, CleanupReason::RemoteDeleted);
    assert_eq!(
        row(&rows, "copy").reason,
        CleanupReason::MergedInto("main".into())
    );
}

#[test]
fn a_missing_remote_default_after_listing_blocks_worktree_removal() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let targets = targets(&list(w));
    run_git(w, &["remote", "set-head", "-d", "origin"]);

    let outcomes = clean_up(w, &targets);

    assert!(
        exists(w, "topic") && tree.join("base").exists(),
        "{outcomes:?}"
    );
    assert!(problem(&outcomes[0]).contains("default branch"));
}

#[test]
fn a_dangling_default_after_listing_cannot_unprotect_the_old_default() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let selected = targets(&list(w));
    run_git(
        w,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/unknown",
        ],
    );

    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic"), "{outcomes:?}");
    assert!(problem(&outcomes[0]).contains("default branch"));
}

#[test]
fn branches_needed_as_local_upstreams_or_git_flow_bases_stay_protected() {
    let f = fixture();
    let w = &f.work;
    for name in ["local-base", "flow-base", "team-base", "free"] {
        run_git(w, &["branch", name]);
    }
    let tree = worktree(&f, "team-base");
    let selected = targets(&list(w));
    run_git(w, &["branch", "--track", "stacked", "local-base"]);
    run_git(w, &["config", "gitflow.branch.stacked.base", "flow-base"]);
    fs::write(
        w.join(".gitflow"),
        "[gitflow \"branch\"]\n master = main\n develop = team-base\n",
    )
    .unwrap();

    let rows = list(w);
    let outcomes = clean_up(w, &selected);

    assert_eq!(names(&rows), ["free", "stacked"]);
    assert!(!exists(w, "free"), "{outcomes:?}");
    assert!(tree.join("base").exists());
    for name in ["local-base", "flow-base", "team-base"] {
        assert!(exists(w, name), "{outcomes:?}");
    }
}

#[test]
fn unreadable_shared_settings_cannot_expose_an_unknown_base() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let selected = targets(&list(w));
    fs::write(w.join(".gitflow"), "[gitflow \"branch").unwrap();

    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic"), "{outcomes:?}");
    assert!(problem(&outcomes[0]).contains("Git Flow"));
}
