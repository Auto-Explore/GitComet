use super::*;
use gitcomet_core::domain::{HistorySolo, HistorySoloSet};
use gitcomet_core::services::{
    CancellationToken, GitRepository, HistoryReadRequest, HistoryReadResult,
};

/// `master` carries `base` then `on-master`; `feature`, branched off `base`,
/// carries `on-feature`. No branch reaches the other's tip commit, which is
/// what makes a solo observable.
fn forked_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    run_git(dir.path(), &["init", "-q", "-b", "master"]);
    run_git(dir.path(), &["config", "user.email", "you@example.com"]);
    run_git(dir.path(), &["config", "user.name", "You"]);
    run_git(dir.path(), &["commit", "--allow-empty", "-qm", "base"]);
    run_git(dir.path(), &["checkout", "-qb", "feature"]);
    run_git(
        dir.path(),
        &["commit", "--allow-empty", "-qm", "on-feature"],
    );
    run_git(dir.path(), &["checkout", "-q", "master"]);
    run_git(dir.path(), &["commit", "--allow-empty", "-qm", "on-master"]);
    dir
}

fn summaries(repo: &dyn GitRepository, mode: HistoryMode, solo: &HistorySoloSet) -> Vec<String> {
    let result = repo
        .read_history(
            mode,
            None,
            solo,
            &HistoryReadRequest::Page {
                limit: 100,
                cursor: None,
                snapshot: None,
            },
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap();
    let HistoryReadResult::Page { page, .. } = result else {
        panic!("expected a page");
    };
    page.commits
        .iter()
        .map(|commit| commit.summary.to_string())
        .collect()
}

#[test]
fn soloing_a_local_branch_walks_only_that_branch() {
    let dir = forked_repo();
    let repo = GixBackend.open(dir.path()).unwrap();

    // All branches sees both tips; the checked-out branch sees only its own.
    let everything = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::default(),
    );
    assert!(everything.contains(&"on-master".to_string()));
    assert!(everything.contains(&"on-feature".to_string()));

    let soloed = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([HistorySolo::local_branch("feature")]),
    );
    assert_eq!(soloed, vec!["on-feature".to_string(), "base".to_string()]);
}

#[test]
fn solo_survives_a_history_mode_that_would_otherwise_seed_head() {
    let dir = forked_repo();
    let repo = GixBackend.open(dir.path()).unwrap();

    // HEAD is `master`, so an unsoloed first-parent walk never reaches
    // `on-feature`. Solo reseeds the walk without changing how it runs.
    assert!(
        !summaries(
            repo.as_ref(),
            HistoryMode::FirstParent,
            &HistorySoloSet::default()
        )
        .contains(&"on-feature".to_string())
    );
    assert_eq!(
        summaries(
            repo.as_ref(),
            HistoryMode::FirstParent,
            &HistorySoloSet::from_iter([HistorySolo::local_branch("feature")]),
        ),
        vec!["on-feature".to_string(), "base".to_string()],
    );
}

#[test]
fn soloing_a_remote_branch_and_a_whole_remote_seed_the_matching_refs() {
    let origin = forked_repo();
    let clone_dir = tempfile::tempdir().unwrap();
    let workdir = clone_dir.path().join("clone");
    run_git(
        clone_dir.path(),
        &[
            "clone",
            "-q",
            &git_remote_url(origin.path()),
            workdir.to_str().unwrap(),
        ],
    );
    // A commit only the clone has, so "everything" and "just origin" differ.
    run_git(&workdir, &["config", "user.email", "you@example.com"]);
    run_git(&workdir, &["config", "user.name", "You"]);
    run_git(&workdir, &["commit", "--allow-empty", "-qm", "local-only"]);

    let repo = GixBackend.open(&workdir).unwrap();

    let remote_branch = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([HistorySolo::remote_branch("origin", "feature")]),
    );
    assert_eq!(
        remote_branch,
        vec!["on-feature".to_string(), "base".to_string()]
    );

    // A whole remote seeds every branch it tracks -- both tips here -- and
    // nothing the clone has added on top.
    let whole_remote = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([HistorySolo::remote("origin")]),
    );
    assert!(whole_remote.contains(&"on-master".to_string()));
    assert!(whole_remote.contains(&"on-feature".to_string()));
    assert!(!whole_remote.contains(&"local-only".to_string()));
}

#[test]
fn a_solo_on_a_missing_ref_walks_nothing() {
    let dir = forked_repo();
    let repo = GixBackend.open(dir.path()).unwrap();

    // A branch deleted after the solo was set must not fail the load: the
    // state layer clears the solo once the branch list confirms it is gone.
    assert!(
        summaries(
            repo.as_ref(),
            HistoryMode::AllBranches,
            &HistorySoloSet::from_iter([HistorySolo::local_branch("does-not-exist")]),
        )
        .is_empty()
    );
}

#[test]
fn solo_targets_that_share_a_tip_still_get_their_own_snapshot() {
    let dir = forked_repo();
    run_git(dir.path(), &["branch", "alias", "feature"]);
    let repo = GixBackend.open(dir.path()).unwrap();

    let snapshot_for = |solo: &HistorySoloSet| {
        let result = repo
            .read_history(
                HistoryMode::AllBranches,
                None,
                solo,
                &HistoryReadRequest::Page {
                    limit: 100,
                    cursor: None,
                    snapshot: None,
                },
                &CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap();
        let HistoryReadResult::Page { snapshot, .. } = result else {
            panic!("expected a page");
        };
        snapshot.expect("gix reports a snapshot")
    };

    // `alias` and `feature` point at the same commit, so only naming the target
    // keeps a refresh under one from being served the other's snapshot.
    assert_ne!(
        snapshot_for(&HistorySoloSet::from_iter([HistorySolo::local_branch(
            "feature"
        )])),
        snapshot_for(&HistorySoloSet::from_iter([HistorySolo::local_branch(
            "alias"
        )])),
    );
}

/// Soloing two branches seeds the walk from both, so the page is the union of
/// what they reach -- that is what makes soloing a pair a comparison.
#[test]
fn soloing_two_branches_shows_the_union_of_what_they_reach() {
    let dir = forked_repo();
    let repo = GixBackend.open(dir.path()).unwrap();

    let both = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([
            HistorySolo::local_branch("feature"),
            HistorySolo::local_branch("master"),
        ]),
    );
    assert!(both.contains(&"on-feature".to_string()));
    assert!(both.contains(&"on-master".to_string()));
    assert!(both.contains(&"base".to_string()));

    // And each alone still excludes the other's tip.
    let feature_only = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([HistorySolo::local_branch("feature")]),
    );
    assert!(!feature_only.contains(&"on-master".to_string()));
}

/// A solo set whose refs have all been deleted walks nothing, but one live ref
/// among dead ones still seeds its own history.
#[test]
fn a_partly_missing_solo_set_still_walks_its_live_refs() {
    let dir = forked_repo();
    let repo = GixBackend.open(dir.path()).unwrap();

    let mixed = summaries(
        repo.as_ref(),
        HistoryMode::AllBranches,
        &HistorySoloSet::from_iter([
            HistorySolo::local_branch("feature"),
            HistorySolo::local_branch("does-not-exist"),
        ]),
    );
    assert_eq!(mixed, vec!["on-feature".to_string(), "base".to_string()]);
}

fn uneven_first_parent_repo() -> tempfile::TempDir {
    let dir = forked_repo();
    run_git_at(
        dir.path(),
        &["commit", "--allow-empty", "-qm", "main-2"],
        300,
    );
    run_git_at(
        dir.path(),
        &["commit", "--allow-empty", "-qm", "main-3"],
        200,
    );
    // A merge must still expose only its first-parent edge and exclude the
    // second parent's unique history unless that branch is also soloed.
    run_git(dir.path(), &["checkout", "-qb", "side", "master~3"]);
    run_git_at(
        dir.path(),
        &["commit", "--allow-empty", "-qm", "side-only"],
        400,
    );
    run_git(dir.path(), &["checkout", "-q", "master"]);
    run_git_at(
        dir.path(),
        &["merge", "--no-ff", "-qm", "merge-side", "side"],
        500,
    );
    dir
}

fn first_parent_solos() -> HistorySoloSet {
    HistorySoloSet::from_iter([
        HistorySolo::local_branch("master"),
        HistorySolo::local_branch("feature"),
    ])
}

#[test]
fn multi_tip_first_parent_solos_keep_children_before_parents_in_pages_and_index() {
    let dir = uneven_first_parent_repo();
    for (commit_graph, shallow) in [(false, false), (true, false), (true, true)] {
        if commit_graph && !shallow {
            run_git(dir.path(), &["commit-graph", "write", "--reachable"]);
        }
        if shallow {
            // One branch stops above the shared base, while the other still
            // reaches it. Stopping one chain must not hide the other's ancestry.
            let boundary = git_stdout(dir.path(), &["rev-parse", "master~3"]);
            std::fs::write(dir.path().join(".git/shallow"), format!("{boundary}\n")).unwrap();
        }
        let repo = GixBackend.open(dir.path()).unwrap();
        let HistoryReadResult::Page { page, .. } = repo
            .read_history(
                HistoryMode::FirstParent,
                None,
                &first_parent_solos(),
                &HistoryReadRequest::Page {
                    limit: 100,
                    cursor: None,
                    snapshot: None,
                },
                &CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap()
        else {
            panic!("expected a page")
        };
        let mut expected = git_stdout(
            dir.path(),
            &["log", "--first-parent", "--format=%H", "master", "feature"],
        )
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        expected.sort();
        let ids = page
            .commits
            .iter()
            .map(|commit| commit.id.as_ref().to_owned())
            .collect::<Vec<_>>();
        let mut actual = ids.clone();
        actual.sort();
        assert_eq!(
            actual, expected,
            "commit_graph={commit_graph}, shallow={shallow}"
        );
        for (row, commit) in page.commits.iter().enumerate() {
            assert!(
                commit.parent_ids.len() <= 1,
                "only the first-parent edge is displayed"
            );
            for parent in &commit.parent_ids {
                if let Some(parent_row) = ids.iter().position(|id| id == parent.as_ref()) {
                    assert!(
                        row < parent_row,
                        "{} precedes its child {} (commit_graph={commit_graph}, shallow={shallow})",
                        parent,
                        commit.summary
                    );
                }
            }
        }
        let index = repo
            .build_history_index(
                HistoryMode::FirstParent,
                None,
                &first_parent_solos(),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
        let range = repo
            .read_history_range(&index, 0..index.len(), &CancellationToken::new())
            .unwrap();
        assert_eq!(range.commits, page.commits);
    }
}

#[test]
fn multi_tip_first_parent_solos_resume_all_branches_after_reopening() {
    let dir = uneven_first_parent_repo();
    let solo = first_parent_solos();
    let repo = GixBackend.open(dir.path()).unwrap();
    let expected = summaries(repo.as_ref(), HistoryMode::FirstParent, &solo);
    for legacy_hint in [false, true] {
        let mut cursor = None;
        let mut snapshot = None;
        let mut actual = Vec::new();
        for _ in 0..=expected.len() {
            // Reopening loses the in-memory walk token on every page.
            let repo = GixBackend.open(dir.path()).unwrap();
            let HistoryReadResult::Page {
                page,
                snapshot: next_snapshot,
            } = repo
                .read_history(
                    HistoryMode::FirstParent,
                    None,
                    &solo,
                    &HistoryReadRequest::Page {
                        limit: 1,
                        cursor,
                        snapshot,
                    },
                    &CancellationToken::new(),
                    &mut |_| {},
                )
                .unwrap()
            else {
                panic!("expected a page")
            };
            actual.extend(page.commits.iter().map(|commit| commit.summary.to_string()));
            cursor = page.next_cursor.clone();
            let Some(next) = cursor.as_mut() else { break };
            assert!(
                next.resume_from.is_none(),
                "multi-tip walks cannot resume from one parent"
            );
            if legacy_hint {
                next.resume_from = page.commits.last().unwrap().parent_ids.first().cloned();
            }
            snapshot = next_snapshot;
        }
        assert_eq!(actual, expected, "legacy_hint={legacy_hint}");
    }
}

#[test]
fn remote_solos_follow_fetch_mappings_and_refresh_them_on_an_open_handle() {
    let dir = forked_repo();
    run_git(dir.path(), &["remote", "add", "origin", "."]);
    run_git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/feature", "master"],
    );
    run_git(
        dir.path(),
        &["update-ref", "refs/remotes/custom/review", "feature"],
    );
    let repo = GixBackend.open(dir.path()).unwrap();
    run_git(
        dir.path(),
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/feature:refs/remotes/custom/review",
        ],
    );
    assert!(
        repo.list_remote_branches()
            .unwrap()
            .iter()
            .any(|branch| branch.remote == "origin" && branch.name == "feature")
    );
    assert_remote_solos(repo.as_ref(), &["on-feature", "base"]);
    run_git(
        dir.path(),
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "^refs/heads/feature",
        ],
    );
    assert_remote_solos(repo.as_ref(), &[]);
    run_git(dir.path(), &["remote", "remove", "origin"]);
    assert_remote_solos(repo.as_ref(), &[]);
}

#[test]
fn whole_remote_solo_includes_topic_head_but_skips_the_head_alias() {
    let dir = forked_repo();
    run_git(dir.path(), &["remote", "add", "origin", "."]);
    run_git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/topic/HEAD", "feature"],
    );
    // Point the alias outside the fetched namespace so including it is visible.
    run_git(
        dir.path(),
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/heads/master",
        ],
    );
    let repo = GixBackend.open(dir.path()).unwrap();
    assert_eq!(
        summaries(
            repo.as_ref(),
            HistoryMode::AllBranches,
            &HistorySoloSet::from_iter([HistorySolo::remote("origin")])
        ),
        ["on-feature", "base"]
    );
}

fn assert_remote_solos(repo: &dyn GitRepository, expected: &[&str]) {
    for target in [
        HistorySolo::remote_branch("origin", "feature"),
        HistorySolo::remote("origin"),
    ] {
        assert_eq!(
            summaries(
                repo,
                HistoryMode::AllBranches,
                &HistorySoloSet::from_iter([target])
            ),
            expected,
        );
    }
}

#[test]
fn remote_solos_ignore_unrelated_and_excluded_dangling_refs() {
    let dir = forked_repo();
    run_git(dir.path(), &["remote", "add", "origin", "."]);
    run_git(dir.path(), &["remote", "add", "other", "."]);
    run_git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/feature", "feature"],
    );
    run_git(
        dir.path(),
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "^refs/heads/excluded",
        ],
    );
    // Test each kind independently: unrelated aliases, the selected remote's
    // own HEAD alias, and branches excluded by a negative fetch refspec.
    for dangling in [
        "refs/remotes/other/HEAD",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/excluded",
    ] {
        run_git(
            dir.path(),
            &["symbolic-ref", dangling, "refs/remotes/other/deleted"],
        );
        let repo = GixBackend.open(dir.path()).unwrap();
        assert_remote_solos(repo.as_ref(), &["on-feature", "base"]);
        let branches = repo.list_remote_branches().unwrap();
        assert_eq!(branches.len(), 1);
        assert_eq!(
            (&*branches[0].remote, &*branches[0].name),
            ("origin", "feature")
        );
        run_git(dir.path(), &["symbolic-ref", "--delete", dangling]);
    }
}

#[test]
fn remote_solos_include_exact_and_wildcard_fetch_destinations_outside_remotes() {
    for (refspec, destination, excluded) in [
        (
            "+refs/heads/feature:refs/custom/review",
            "refs/custom/review",
            "refs/custom/master",
        ),
        (
            "+refs/heads/*:refs/custom/*",
            "refs/custom/feature",
            "refs/custom/master",
        ),
        (
            "+refs/heads/*:refs/heads/fetched/*",
            "refs/heads/fetched/feature",
            "refs/heads/fetched/master",
        ),
    ] {
        let dir = forked_repo();
        run_git(dir.path(), &["remote", "add", "origin", "."]);
        run_git(dir.path(), &["config", "remote.origin.fetch", refspec]);
        run_git(
            dir.path(),
            &[
                "config",
                "--add",
                "remote.origin.fetch",
                "^refs/heads/master",
            ],
        );
        run_git(dir.path(), &["update-ref", destination, "feature"]);
        run_git(dir.path(), &["update-ref", excluded, "master"]);
        // A fetched tag and an unmapped conventional tracking ref must not
        // contribute the other branch's unique history.
        run_git(
            dir.path(),
            &["update-ref", "refs/remotes/origin/stale", "master"],
        );
        run_git(
            dir.path(),
            &[
                "config",
                "--add",
                "remote.origin.fetch",
                "+refs/tags/release:refs/tags/fetched-release",
            ],
        );
        run_git(
            dir.path(),
            &["update-ref", "refs/tags/fetched-release", "master"],
        );
        for packed in [false, true] {
            if packed {
                run_git(dir.path(), &["pack-refs", "--all"]);
            }
            let repo = GixBackend.open(dir.path()).unwrap();
            assert_remote_solos(repo.as_ref(), &["on-feature", "base"]);
            let branches = repo.list_remote_branches().unwrap();
            assert_eq!(branches.len(), 1, "{refspec}, packed={packed}");
            assert_eq!(
                (&*branches[0].remote, &*branches[0].name),
                ("origin", "feature")
            );
        }
    }
}
