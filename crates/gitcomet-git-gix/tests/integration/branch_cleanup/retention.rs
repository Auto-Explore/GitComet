use super::*;

#[test]
fn reftable_cleanup_preserves_a_tag_named_like_the_missing_ref() {
    if !crate::formats::reftable_available() {
        return;
    }
    let f = fixture();
    let w = &f.work;
    run_git(w, &["refs", "migrate", "--ref-format=reftable"]);
    run_git(w, &["branch", "topic"]);
    worktree(&f, "topic");
    run_git(w, &["tag", "refs/heads/topic", "main"]);
    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        run_git(w, &["update-ref", "-d", "refs/heads/topic"]);
    });
    assert!(!outcomes[0].deleted(), "{outcomes:?}");
    assert_eq!(git_stdout(w, &["tag"]), "refs/heads/topic", "{outcomes:?}");
}

#[test]
fn check_the_tip_again_before_removing_a_later_worktree() {
    let f = fixture();
    let [_, second] = two_worktrees(&f);
    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        if second.is_dir() {
            commit(&second, "another");
        }
    });
    assert!(second.join("another").exists(), "{outcomes:?}");
    assert!(exists(&f.work, "two"));
}

#[test]
fn check_the_loss_again_after_removing_the_worktree() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    worktree(&f, "topic");
    run_git(w, &["tag", "backup", "topic"]);
    assert_eq!(row(&list(w), "topic").lost_commits, LostCommits::Counted(0));

    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        run_git(w, &["tag", "-d", "backup"]);
    });

    assert!(exists(w, "topic"), "{outcomes:?}");
}

#[test]
fn a_symbolic_alias_is_not_an_independent_copy() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    run_git(w, &["symbolic-ref", "refs/heads/alias", "refs/heads/topic"]);

    let topic = row(&list(w), "topic");

    assert_ne!(topic.lost_commits, LostCommits::Counted(0), "{topic:?}");
}

#[test]
fn reftable_stop_finishes_the_current_branch_with_an_attached_operation() {
    if !crate::formats::reftable_available() {
        return;
    }
    let f = fixture();
    run_git(&f.work, &["refs", "migrate", "--ref-format=reftable"]);
    let [first, second] = two_worktrees(&f);
    let operation = GitOperationContext::new("Clean up branches", |_, _| {});
    let _scope = git_operation::attach(&operation);

    let outcomes = clean_up_interrupted(&f, operation.cancellation(), || {
        operation.cancellation().cancel()
    });

    assert_eq!(
        outcomes[0].result,
        BranchCleanupResult::Deleted,
        "{outcomes:?}"
    );
    assert!(!first.exists() && !exists(&f.work, "one"));
    assert!(second.exists() && exists(&f.work, "two"));
}

#[test]
fn unsafe_choices_cannot_authorize_deletion_with_or_without_a_worktree() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    let tree = worktree(&f, "topic");
    let mut choice = row(&list(w), "topic").target();
    assert_eq!(choice.lost_commits, LostCommits::Counted(1));

    for loss in [
        LostCommits::Counted(1),
        LostCommits::Unknown,
        LostCommits::Counted(0),
    ] {
        choice.lost_commits = loss;
        let outcomes = clean_up(w, &[choice.clone()]);
        assert!(!outcomes[0].deleted(), "{outcomes:?}");
        assert!(outcomes[0].removed_worktree.is_none());
        assert!(tree.join("topic").exists() && exists(w, "topic"));
    }
    run_git(w, &["branch", "merged"]);
    let mut merged = row(&list(w), "merged").target();
    for loss in [LostCommits::Unknown, LostCommits::Counted(1)] {
        merged.lost_commits = loss;
        let outcomes = clean_up(w, &[merged.clone()]);
        assert!(!outcomes[0].deleted(), "{outcomes:?}");
        assert!(exists(w, "merged"));
    }
}

#[test]
fn a_new_merge_does_not_make_an_unsafe_old_selection_valid() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    let choice = row(&list(w), "topic").target();
    assert_eq!(choice.lost_commits, LostCommits::Counted(1));
    merge(w, "topic");

    let outcomes = clean_up(w, &[choice]);

    assert!(!outcomes[0].deleted(), "{outcomes:?}");
    assert!(exists(w, "topic"));
    let refreshed = targets(&list(w));
    assert!(clean_up(w, &refreshed)[0].deleted());
}

#[test]
fn a_symbolic_tag_or_remote_cannot_keep_a_tip_alive() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    run_git(w, &["symbolic-ref", "refs/tags/alias", "refs/heads/topic"]);
    run_git(
        w,
        &[
            "symbolic-ref",
            "refs/remotes/origin/alias",
            "refs/heads/topic",
        ],
    );

    let topic = row(&list(w), "topic");

    assert_ne!(topic.lost_commits, LostCommits::Counted(0), "{topic:?}");
    assert!(!clean_up(w, &[topic.target()])[0].deleted());
    assert!(exists(w, "topic"));
}

#[test]
fn replacement_parents_cannot_prove_that_a_tip_is_retained() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    commit(w, "other");
    run_git(w, &["replace", "--graft", "main", "topic"]);
    assert!(
        git_output(w, &["merge-base", "--is-ancestor", "topic", "main"])
            .status
            .success()
    );

    let branch = row(&list(w), "topic");

    assert_ne!(branch.lost_commits, LostCommits::Counted(0));
    assert!(!clean_up(w, &[branch.target()])[0].deleted());
    assert!(exists(w, "topic"));
}

#[test]
fn losing_the_only_tag_during_a_batch_also_protects_the_later_checkout() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "one"]);
    let first = worktree(&f, "one");
    branch(w, "two");
    published_then_pruned(&f, "two");
    let second = worktree(&f, "two");
    run_git(w, &["tag", "-am", "protected", "backup", "two"]);
    assert!(row(&list(w), "two").can_delete());

    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        run_git(w, &["tag", "-d", "backup"]);
    });

    assert!(!first.exists() && !exists(w, "one"), "{outcomes:?}");
    assert!(second.join("two").exists() && exists(w, "two"));
    assert!(outcomes[1].removed_worktree.is_none());
}

#[test]
fn a_busy_branch_cannot_lose_its_checkout() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let targets = targets(&list(w));
    fs::write(w.join(".git/refs/heads/topic.lock"), "busy").unwrap();

    let outcomes = clean_up(w, &targets);

    assert!(
        tree.join("base").exists() && exists(w, "topic"),
        "{outcomes:?}"
    );
    assert!(outcomes[0].removed_worktree.is_none());
}

#[test]
fn a_prepared_deletion_prevents_a_concurrent_writer_from_removing_the_retaining_tag() {
    let f = fixture();
    let w = &f.work;
    branch(w, "topic");
    published_then_pruned(&f, "topic");
    run_git(w, &["tag", "-am", "protected", "backup", "topic"]);
    let backup = git_stdout(w, &["rev-parse", "refs/tags/backup"]);
    let targets = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = prepared && grep -q 'refs/heads/topic$'; then
    if git -c core.hooksPath=no-hooks update-ref -d refs/tags/backup; then
        echo removed > competing-update
    else
        echo protected > competing-update
    fi
fi
"#,
    );

    let outcomes = clean_up(w, &targets);

    assert!(outcomes[0].deleted() && !exists(w, "topic"), "{outcomes:?}");
    assert_eq!(
        fs::read_to_string(w.join("competing-update"))
            .unwrap()
            .trim(),
        "protected"
    );
    assert_eq!(git_stdout(w, &["rev-parse", "refs/tags/backup"]), backup);
}

#[test]
fn a_branch_referenced_by_a_symbolic_checkout_stays_intact() {
    let f = fixture();
    check_symbolic_checkout(&f);
}

#[test]
fn a_symbolic_reftable_checkout_keeps_the_branch_it_resolves_to() {
    if !crate::formats::reftable_available() {
        return;
    }
    let f = fixture();
    run_git(&f.work, &["refs", "migrate", "--ref-format=reftable"]);
    check_symbolic_checkout(&f);
}

fn check_symbolic_checkout(f: &Fixture) {
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let targets = targets(&list(w));
    let linked = w.parent().unwrap().join("other");
    run_git(
        w,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ],
    );
    run_git(w, &["symbolic-ref", "refs/heads/alias", "refs/heads/topic"]);
    run_git(&linked, &["symbolic-ref", "HEAD", "refs/heads/alias"]);
    let before = git_stdout(&linked, &["rev-parse", "HEAD"]);
    assert_eq!(
        git_stdout(&linked, &["symbolic-ref", "--no-recurse", "HEAD"]),
        "refs/heads/alias"
    );

    let outcomes = clean_up(w, &targets);

    assert!(exists(w, "topic"), "{outcomes:?}");
    if let Some(current) = list(w).iter().find(|row| row.name == "topic") {
        let outcomes = clean_up(w, &[current.target()]);
        assert!(exists(w, "topic") && linked.is_dir(), "{outcomes:?}");
        assert!(!current.can_delete(), "{current:?}");
    }
    assert_eq!(git_stdout(&linked, &["rev-parse", "HEAD"]), before);
    assert!(linked.join("base").exists());
}

#[test]
fn a_registration_missing_its_location_cannot_hide_a_checked_out_branch() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let targets = targets(&list(w));
    let tree = worktree(&f, "topic");
    let gitdir = PathBuf::from(git_stdout(&tree, &["rev-parse", "--absolute-git-dir"]));
    fs::rename(gitdir.join("gitdir"), gitdir.join("missing")).unwrap();

    let outcomes = clean_up(w, &targets);

    assert!(
        exists(w, "topic") && tree.join("base").exists(),
        "{outcomes:?}"
    );
}

#[test]
fn setting_a_protected_upstream_during_preparation_keeps_the_branch_and_checkout() {
    for linked in [false, true] {
        let f = fixture();
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let tree = linked.then(|| worktree(&f, "topic"));
        let selected = targets(&list(w));
        fs::create_dir_all(w.join(".git/hooks")).unwrap();
        gitcomet_core::test_support::script::install_hook(
            w,
            "reference-transaction",
            r#"#!/bin/sh
if test "$1" = prepared && grep -q 'refs/heads/topic$'; then
    git config branch.topic.remote origin
    git config branch.topic.merge refs/heads/main
fi
"#,
        );

        let outcomes = clean_up(w, &selected);

        assert!(exists(w, "topic"), "{outcomes:?}");
        assert!(outcomes[0].removed_worktree.is_none(), "{outcomes:?}");
        if let Some(tree) = tree {
            assert!(tree.join("base").exists());
        }
        assert_eq!(
            git_stdout(w, &["config", "branch.topic.merge"]),
            "refs/heads/main"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_verbose_transaction_hook_can_finish_before_cleanup_needs_its_result() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let selected = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = prepared; then
    (dd if=/dev/zero bs=4096 count=128 2>/dev/null && touch drained) </dev/null >&2 &
    attempts=0
    until test -f drained; do
        attempts=$((attempts + 1))
        if test "$attempts" -ge 100; then
            touch stalled
            break
        fi
        sleep 0.02
    done
fi
"#,
    );

    let outcomes = clean_up(w, &selected);

    assert!(outcomes[0].deleted() && !exists(w, "topic"));
    assert!(!w.join("stalled").exists());
    assert!(w.join("drained").exists());
}

#[test]
fn a_rejected_transaction_preserves_the_worktree_and_reports_the_hook_error() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let selected = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = prepared; then
    echo 'refused by repository policy' >&2
    exit 1
fi
"#,
    );

    let outcomes = clean_up(w, &selected);

    assert!(
        problem(&outcomes[0]).contains("refused by repository policy"),
        "{outcomes:?}"
    );
    assert!(exists(w, "topic") && tree.join("base").exists());
    assert!(outcomes[0].removed_worktree.is_none());
}
