use super::*;

fn on_each_backend(check: impl Fn(&Fixture)) {
    for reftable in [false, true] {
        if reftable && !crate::formats::reftable_available() {
            continue;
        }
        let f = fixture();
        if reftable {
            run_git(&f.work, &["refs", "migrate", "--ref-format=reftable"]);
        }
        check(&f);
    }
}

#[test]
fn the_branch_reflog_can_be_the_only_record_of_an_earlier_tip() {
    on_each_backend(|f| {
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let selected = row(&list(w), "topic");
        assert!(selected.can_delete());
        let lost = git_stdout(w, &["commit-tree", "HEAD^{tree}", "-m", "unpublished"]);
        run_git(w, &["update-ref", "refs/heads/topic", &lost]);
        run_git(w, &["update-ref", "refs/heads/topic", "main"]);
        assert!(!git_stdout(w, &["rev-list", "--all"]).contains(&lost));
        assert_eq!(git_stdout(w, &["rev-parse", "topic@{1}"]), lost);

        let shown = row(&list(w), "topic");
        let outcomes = clean_up(w, &[selected.target()]);

        assert!(exists(w, "topic") && !outcomes[0].deleted(), "{outcomes:?}");
        assert_eq!(shown.lost_commits, LostCommits::UnverifiedReflog);
        assert!(!shown.can_delete(), "{shown:?}");
        assert_eq!(git_stdout(w, &["rev-parse", "topic@{1}"]), lost);
    });
}

#[test]
fn an_unreferenced_detached_commit_in_a_worktree_reflog_stays_recoverable() {
    on_each_backend(|f| {
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let tree = worktree(f, "topic");
        let selected = row(&list(w), "topic");
        assert!(selected.can_delete());
        run_git(&tree, &["checkout", "-q", "--detach"]);
        commit(&tree, "detached");
        let lost = git_stdout(&tree, &["rev-parse", "HEAD"]);
        run_git(&tree, &["checkout", "-q", "topic"]);
        assert!(!git_stdout(w, &["rev-list", "--all"]).contains(&lost));
        assert!(git_stdout(&tree, &["status", "--porcelain", "--ignored"]).is_empty());

        let shown = row(&list(w), "topic");
        let outcomes = clean_up(w, &[selected.target()]);

        assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
        assert!(!shown.can_delete(), "{shown:?}");
        assert_eq!(git_stdout(&tree, &["rev-parse", "HEAD@{1}"]), lost);
    });
}

#[test]
fn an_unmerged_private_orig_head_survives_cleanup() {
    on_each_backend(|f| {
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let tree = worktree(f, "topic");
        let selected = targets(&list(w));
        let lost = git_stdout(&tree, &["commit-tree", "HEAD^{tree}", "-m", "prior"]);
        run_git(&tree, &["update-ref", "ORIG_HEAD", &lost]);

        let shown = row(&list(w), "topic");
        let outcomes = clean_up(w, &selected);

        assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
        assert!(!shown.can_delete(), "{shown:?}");
        assert_eq!(git_stdout(&tree, &["rev-parse", "ORIG_HEAD"]), lost);
    });
}

#[test]
fn committed_ancestors_in_the_reflogs_do_not_block_safe_deletion() {
    on_each_backend(|f| {
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let tree = worktree(f, "topic");
        commit(&tree, "one");
        commit(&tree, "two");
        merge(w, "topic");

        let selected = row(&list(w), "topic");
        assert!(selected.can_delete(), "{selected:?}");
        let outcomes = clean_up(w, &[selected.target()]);

        assert!(outcomes[0].deleted() && !tree.exists(), "{outcomes:?}");
        assert!(!exists(w, "topic"));
    });
}

#[test]
fn the_worktrees_other_private_root_refs_survive_cleanup() {
    on_each_backend(|f| {
        let w = &f.work;
        run_git(w, &["branch", "topic"]);
        let tree = worktree(f, "topic");
        let selected = targets(&list(w));
        let lost = git_stdout(&tree, &["commit-tree", "HEAD^{tree}", "-m", "saved"]);
        run_git(&tree, &["update-ref", "SAVED_HEAD", &lost]);
        assert!(
            !git_output(w, &["rev-parse", "--verify", "SAVED_HEAD"])
                .status
                .success()
        );

        let shown = row(&list(w), "topic");
        let outcomes = clean_up(w, &selected);

        assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
        assert!(!shown.can_delete(), "{shown:?}");
        assert_eq!(git_stdout(&tree, &["rev-parse", "SAVED_HEAD"]), lost);
    });
}
