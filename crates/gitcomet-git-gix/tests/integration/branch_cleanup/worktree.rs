use super::*;

fn index_flagged_edit(flag: &str) {
    let f = fixture();
    run_git(&f.work, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let choice = targets(&list(&f.work));
    run_git(&tree, &["update-index", flag, "base"]);
    let file = tree.join("base");
    fs::write(&file, "local edits").unwrap();

    let blocked = row(&list(&f.work), "topic").blocked();
    let outcomes = clean_up(&f.work, &choice);

    assert_eq!(
        fs::read_to_string(file).as_deref().ok(),
        Some("local edits"),
        "{outcomes:?}"
    );
    assert!(exists(&f.work, "topic"));
    assert!(blocked.is_some());
}

#[test]
fn preserve_tracked_edits_marked_assume_unchanged() {
    index_flagged_edit("--assume-unchanged");
}

#[test]
fn preserve_tracked_edits_marked_skip_worktree() {
    index_flagged_edit("--skip-worktree");
}

#[test]
fn preserve_a_nested_locked_worktree() {
    let f = fixture();
    run_git(&f.work, &["branch", "outer"]);
    let outer = worktree(&f, "outer");
    fs::write(f.work.join(".git/info/exclude"), ".worktrees/\n").unwrap();
    let inner = outer.join(".worktrees/inner");
    run_git(
        &outer,
        &["worktree", "add", "-q", "-b", "inner", ".worktrees/inner"],
    );
    run_git(&inner, &["worktree", "lock", "."]);
    let file = inner.join("base");
    fs::write(&file, "uncommitted edits").unwrap();

    let rows = list(&f.work);
    let outcomes = clean_up(&f.work, &[row(&rows, "outer").target()]);

    assert_eq!(
        fs::read_to_string(file).as_deref().ok(),
        Some("uncommitted edits"),
        "{outcomes:?}"
    );
    assert!(exists(&f.work, "outer"));
    assert!(row(&rows, "outer").blocked().is_some());
}

#[cfg(unix)]
#[test]
fn a_symlink_must_not_redirect_removal_to_an_unchecked_worktree() {
    let f = fixture();
    let [one, two] = two_worktrees(&f);
    fs::rename(&one, one.with_extension("moved")).unwrap();
    std::os::unix::fs::symlink(&two, &one).unwrap();

    let rows = list(&f.work);
    let outcomes = clean_up(&f.work, &[row(&rows, "one").target()]);

    assert!(two.join("base").exists(), "{outcomes:?}");
    assert!(row(&rows, "one").blocked().is_some());
    assert!(row(&rows, "two").blocked().is_some());
}

#[test]
fn ignored_files_alone_protect_the_checkout_even_if_created_after_listing() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    fs::write(w.join(".git/info/exclude"), ".env\nbuild/\n").unwrap();
    let tree = worktree(&f, "topic");
    let before = row(&list(w), "topic");
    assert!(before.blocked().is_none());
    fs::write(tree.join(".env"), "private").unwrap();
    fs::create_dir(tree.join("build")).unwrap();
    fs::write(tree.join("build/only-copy"), "local").unwrap();
    assert!(git_stdout(&tree, &["status", "--porcelain"]).is_empty());

    let blocked = row(&list(w), "topic").blocked();
    let outcomes = clean_up(w, &[before.target()]);

    assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
    assert!(blocked.is_some());
    assert_eq!(fs::read_to_string(tree.join(".env")).unwrap(), "private");
    assert_eq!(
        fs::read_to_string(tree.join("build/only-copy")).unwrap(),
        "local"
    );
    assert!(outcomes[0].removed_worktree.is_none());
}

#[test]
fn ignored_files_created_during_a_batch_protect_a_later_worktree() {
    let f = fixture();
    let [first, second] = two_worktrees(&f);
    fs::write(f.work.join(".git/info/exclude"), ".env\n").unwrap();

    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        if second.is_dir() {
            fs::write(second.join(".env"), "private").unwrap();
        }
    });

    assert!(!first.exists() && !exists(&f.work, "one"));
    assert!(second.is_dir() && exists(&f.work, "two"), "{outcomes:?}");
    assert_eq!(fs::read_to_string(second.join(".env")).unwrap(), "private");
}

#[test]
fn hidden_by_a_clean_filter_is_still_user_data() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let targets = targets(&list(w));
    fs::write(w.join(".git/info/attributes"), "base filter=mask\n").unwrap();
    run_git(w, &["config", "filter.mask.clean", "printf base"]);
    fs::write(tree.join("base"), "original data").unwrap();
    run_git(&tree, &["add", "base"]);
    assert!(git_stdout(&tree, &["status", "--porcelain"]).is_empty());

    let outcomes = clean_up(w, &targets);

    assert!(tree.is_dir() && exists(w, "topic"), "{outcomes:?}");
    assert_eq!(
        fs::read_to_string(tree.join("base")).unwrap(),
        "original data"
    );
}

#[test]
fn check_ignored_paths_after_acquiring_the_ref_locks() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    fs::write(w.join(".git/info/exclude"), ".env\n").unwrap();
    let targets = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "reference-transaction",
        r#"#!/bin/sh
if test "$1" = prepared && grep -q 'refs/heads/topic$'; then
    printf 'private' > ../tree-topic/.env
fi
"#,
    );

    let outcomes = clean_up(w, &targets);

    assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
    assert_eq!(fs::read_to_string(tree.join(".env")).unwrap(), "private");
    assert!(problem(&outcomes[0]).contains("ignored"), "{outcomes:?}");
}

#[test]
fn losing_the_committed_blob_protects_the_last_working_copy() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let targets = targets(&list(w));
    let blob = git_stdout(w, &["rev-parse", "topic:base"]);
    let object = w.join(".git/objects").join(&blob[..2]).join(&blob[2..]);
    fs::rename(object, f.root.path().join("unavailable")).unwrap();

    let outcomes = clean_up(w, &targets);

    assert!(
        exists(w, "topic") && tree.join("base").exists(),
        "{outcomes:?}"
    );
}

#[test]
fn a_link_to_a_sibling_private_git_dir_must_not_redirect_cleanup() {
    let f = fixture();
    let [one, two] = two_worktrees(&f);
    let targets = targets(&list(&f.work));
    fs::copy(two.join(".git"), one.join(".git")).unwrap();

    let outcomes = clean_up(&f.work, &targets[..1]);

    assert!(
        exists(&f.work, "one") && one.join("base").exists(),
        "{outcomes:?}"
    );
    assert!(exists(&f.work, "two") && two.join("base").exists());
}

#[test]
fn a_clean_tree_with_nested_tracked_files_and_absent_sparse_files_can_go() {
    let f = fixture();
    let w = &f.work;
    fs::create_dir(w.join("src")).unwrap();
    commit(w, "src/kept");
    fs::write(
        w.join(".git/info/attributes"),
        "*.bin filter=unused\nsrc/* text\n",
    )
    .unwrap();
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    run_git(&tree, &["update-index", "--skip-worktree", "base"]);
    fs::rename(tree.join("base"), f.root.path().join("sparse")).unwrap();
    let rows = list(w);
    assert!(row(&rows, "topic").can_delete(), "{rows:?}");

    let outcomes = clean_up(w, &targets(&rows));

    assert!(!exists(w, "topic") && !tree.exists(), "{outcomes:?}");
}

/// `git check-attr` prints the first two like filters with those names.
#[test]
fn only_an_attribute_that_names_a_filter_keeps_the_worktree() {
    for (attribute, kept) in [
        ("-filter", false),
        ("filter", false),
        ("filter=unset", true),
        ("filter=set", true),
    ] {
        let f = fixture();
        let w = &f.work;
        fs::write(
            w.join(".git/info/attributes"),
            format!("base {attribute}\n"),
        )
        .unwrap();
        run_git(w, &["branch", "topic"]);
        let tree = worktree(&f, "topic");
        let rows = list(w);
        let blocked = row(&rows, "topic").blocked();
        assert_eq!(
            blocked,
            kept.then_some(CleanupBlocker::Filter),
            "{attribute}"
        );

        let outcomes = clean_up(w, &[row(&rows, "topic").target()]);

        assert_eq!(tree.exists(), kept, "{attribute}: {outcomes:?}");
        assert_eq!(exists(w, "topic"), kept, "{attribute}: {outcomes:?}");
    }
}

#[test]
fn files_created_by_a_monitor_must_not_be_lost_during_git_removal() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    fs::write(w.join(".git/info/exclude"), ".env\n").unwrap();
    let selected = targets(&list(w));
    fs::create_dir_all(w.join(".git/hooks")).unwrap();
    gitcomet_core::test_support::script::install_hook(
        w,
        "monitor",
        r#"#!/bin/sh
if test -f .git; then
    echo created > ../monitor-ran
    printf 'private' > .env
fi
exit 1
"#,
    );
    let monitor = w.join(".git/hooks/monitor");
    run_git(w, &["config", "core.fsmonitor", monitor.to_str().unwrap()]);

    let outcomes = clean_up(w, &selected);

    if w.parent().unwrap().join("monitor-ran").exists() {
        assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
        assert_eq!(fs::read_to_string(tree.join(".env")).unwrap(), "private");
    } else {
        assert!(outcomes[0].deleted() && !tree.exists(), "{outcomes:?}");
    }
}

#[test]
fn a_single_ignored_file_in_a_tracked_subfolder_blocks_listing_and_deletion() {
    let f = fixture();
    let w = &f.work;
    fs::create_dir(w.join("src")).unwrap();
    fs::write(w.join(".gitignore"), "src/*.local\n").unwrap();
    run_git(w, &["add", ".gitignore"]);
    commit(w, "src/tracked");
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let selected = targets(&list(w));
    fs::write(tree.join("src/config.local"), "local settings").unwrap();
    assert!(git_stdout(&tree, &["status", "--porcelain"]).is_empty());

    assert!(!row(&list(w), "topic").can_delete());
    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic") && !outcomes[0].deleted(), "{outcomes:?}");
    assert_eq!(
        fs::read_to_string(tree.join("src/config.local")).unwrap(),
        "local settings"
    );
}

#[test]
fn a_private_worktree_ref_must_survive_cleanup_for_each_ref_format() {
    for reftable in [false, true] {
        if reftable && !crate::formats::reftable_available() {
            continue;
        }
        let f = fixture();
        let w = &f.work;
        if reftable {
            run_git(w, &["refs", "migrate", "--ref-format=reftable"]);
        }
        run_git(w, &["branch", "topic"]);
        let tree = worktree(&f, "topic");
        let selected = targets(&list(w));
        let commit = git_stdout(&tree, &["commit-tree", "HEAD^{tree}", "-m", "private"]);
        let reference = "refs/worktree/only-copy";
        run_git(&tree, &["update-ref", reference, &commit]);
        assert!(
            !git_output(w, &["show-ref", "--verify", reference])
                .status
                .success()
        );
        assert!(git_stdout(&tree, &["status", "--porcelain"]).is_empty());

        let rows = list(w);
        let outcomes = clean_up(w, &selected);

        assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
        assert!(!row(&rows, "topic").can_delete(), "{rows:?}");
        assert_eq!(git_stdout(&tree, &["rev-parse", reference]), commit);
    }
}

#[test]
fn private_worktree_configuration_is_preserved() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let selected = targets(&list(w));
    run_git(w, &["config", "extensions.worktreeConfig", "true"]);
    run_git(&tree, &["config", "--worktree", "user.name", "Local user"]);

    let rows = list(w);
    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic") && tree.is_dir(), "{outcomes:?}");
    assert!(!row(&rows, "topic").can_delete(), "{rows:?}");
    assert_eq!(
        git_stdout(&tree, &["config", "--worktree", "user.name"]),
        "Local user"
    );
}

#[test]
fn sha256_cleanup_preserves_ignored_files_and_then_removes_a_verified_clean_checkout() {
    for format in ["files", "reftable"] {
        if format == "reftable" && !crate::formats::reftable_available() {
            continue;
        }
        let repo = crate::formats::fixture("sha256", format);
        let w = repo.path();
        commit(w, "base");
        run_git(w, &["branch", "topic"]);
        run_git(w, &["pack-refs", "--all"]);
        run_git(w, &["repack", "-ad"]);
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("checkout");
        run_git(
            w,
            &["worktree", "add", "-q", tree.to_str().unwrap(), "topic"],
        );
        fs::write(w.join(".git/info/exclude"), ".env\n").unwrap();
        let selected = row(&list(w), "topic");
        assert!(selected.can_delete(), "{selected:?}");
        assert_eq!(selected.tip.as_ref().len(), 64);
        fs::write(tree.join(".env"), "private").unwrap();

        let outcomes = clean_up(w, &[selected.target()]);

        assert!(exists(w, "topic") && !outcomes[0].deleted(), "{outcomes:?}");
        assert_eq!(fs::read_to_string(tree.join(".env")).unwrap(), "private");
        fs::rename(tree.join(".env"), root.path().join("saved")).unwrap();

        let outcomes = clean_up(w, &targets(&list(w)));

        assert!(outcomes[0].deleted() && !tree.exists(), "{outcomes:?}");
        assert!(!exists(w, "topic"));
        assert_eq!(git_stdout(w, &["rev-parse", "main"]), selected.tip.as_ref());
    }
}

fn preserve_private_file(name: &str) {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let selected = targets(&list(w));
    let private = PathBuf::from(git_stdout(&tree, &["rev-parse", "--absolute-git-dir"]));
    let file = private.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "unfinished work").unwrap();
    assert!(git_stdout(&tree, &["status", "--porcelain", "--ignored"]).is_empty());

    let shown = row(&list(w), "topic");
    let outcomes = clean_up(w, &selected);

    assert!(exists(w, "topic") && tree.is_dir(), "{name}: {outcomes:?}");
    assert!(!shown.can_delete(), "{shown:?}");
    assert_eq!(fs::read_to_string(file).unwrap(), "unfinished work");
}

#[test]
fn an_unrecognized_private_file_is_never_discarded() {
    preserve_private_file("info/notes");
    preserve_private_file("logs/saved");
}

#[test]
fn an_uncommitted_message_is_never_discarded() {
    preserve_private_file("COMMIT_EDITMSG");
}

#[test]
fn a_clean_filter_cannot_create_an_ignored_file_during_removal() {
    let f = fixture();
    let w = &f.work;
    run_git(w, &["branch", "topic"]);
    let tree = worktree(&f, "topic");
    let selected = targets(&list(w));
    fs::write(w.join(".git/info/exclude"), ".env\n").unwrap();
    fs::write(w.join(".git/info/attributes"), "base filter=save\n").unwrap();
    run_git(
        w,
        &[
            "config",
            "filter.save.clean",
            r#"case "$GIT_CONFIG_PARAMETERS" in *status.showUntrackedFiles*) printf private > .env;; esac; cat"#,
        ],
    );
    fs::OpenOptions::new()
        .write(true)
        .open(tree.join("base"))
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(COMMITTED))
        .unwrap();

    let outcomes = clean_up(w, &selected);

    assert!(tree.is_dir() && exists(w, "topic"), "{outcomes:?}");
    assert!(!outcomes[0].deleted() && !tree.join(".env").exists());
    assert_eq!(
        row(&list(w), "topic").blocked(),
        Some(CleanupBlocker::Filter)
    );
}
