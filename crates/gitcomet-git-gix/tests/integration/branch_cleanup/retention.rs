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
