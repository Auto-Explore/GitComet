use super::*;
use gitcomet_core::domain::{HeadTracking, Upstream};
use gitcomet_core::history_perf::{Work, capture, count};
use gitcomet_core::services::{GitBackend, GitRepository};

mod publication;

fn tracking_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote");
    let local = root.path().join("local");
    fs::create_dir(&remote).unwrap();
    init_test_repo(&remote);
    git_success(&remote, &["checkout", "-b", "main"]);
    commit_file(&remote, "file", "first", "first");
    let output = git_command()
        .args(["clone", "-q"])
        .arg(&remote)
        .arg(&local)
        .output()
        .unwrap();
    assert!(output.status.success());
    (root, remote, local)
}

#[test]
fn head_tracking_pairs_current_branch_upstream_and_divergence() {
    let (_root, remote, local) = tracking_fixture();
    for value in ["second", "third", "fourth"] {
        commit_file(&remote, "file", value, value);
    }
    git_success(&local, &["fetch", "origin"]);
    let repo = open_repo(&local);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Tracking {
            branch: "main".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: Some(UpstreamDivergence {
                ahead: 0,
                behind: 3,
            }),
        }
    );
    git_success(&local, &["checkout", "-b", "other"]);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Untracked {
            branch: "other".into(),
        }
    );
    git_success(&local, &["checkout", "--detach"]);
    assert_eq!(
        repo.head_tracking(&CancellationToken::new()).unwrap(),
        HeadTracking::Detached
    );
}

#[test]
fn head_tracking_preserves_configured_upstream_when_tracking_target_is_missing() {
    let (_root, _remote, local) = tracking_fixture();
    git_success(&local, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(
        open_repo(&local)
            .head_tracking(&CancellationToken::new())
            .unwrap(),
        HeadTracking::Tracking {
            branch: "main".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: None,
        }
    );
}

#[test]
fn head_tracking_checks_cancellation_before_reopening_a_broken_repository() {
    let (_root, _remote, local) = tracking_fixture();
    let repo = open_repo(&local);
    // Breaks the reopen but not the operation lease, which comes first.
    fs::remove_file(local.join(".git/HEAD")).unwrap();
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let error = repo.head_tracking(&cancellation).unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error:?}");
}

#[test]
fn head_tracking_preserves_configured_upstream_for_an_unborn_branch() {
    let (_root, _remote, local) = tracking_fixture();
    git_success(&local, &["checkout", "--orphan", "unborn"]);
    git_success(&local, &["config", "branch.unborn.remote", "origin"]);
    git_success(
        &local,
        &["config", "branch.unborn.merge", "refs/heads/main"],
    );
    assert_eq!(
        open_repo(&local)
            .head_tracking(&CancellationToken::new())
            .unwrap(),
        HeadTracking::Tracking {
            branch: "unborn".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into()
            },
            divergence: None,
        }
    );
}

#[test]
fn head_tracking_reads_each_linked_worktrees_own_head() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    git_success(&local, &["fetch", "origin"]);
    git_success(&local, &["branch", "--track", "linked", "origin/main"]);
    let linked = root.path().join("linked");
    git_success(
        &local,
        &["worktree", "add", linked.to_str().unwrap(), "linked"],
    );
    let token = CancellationToken::new();
    let common = gitcomet_core::path_utils::canonicalize_or_original(local.join(".git"));
    for (path, branch, behind) in [(&local, "main", 1), (&linked, "linked", 0)] {
        let expected = HeadTracking::Tracking {
            branch: branch.into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: Some(UpstreamDivergence { ahead: 0, behind }),
        };
        assert_eq!(open_repo(path).head_tracking(&token).unwrap(), expected);
        let snapshot = crate::backend::GixBackend
            .repository_tab_tracking(path, &token)
            .unwrap();
        assert_eq!(snapshot.tracking, expected);
        assert_eq!(snapshot.location.common_dir.as_ref(), Some(&common));
        assert_eq!(snapshot.location.linked, path == &linked);
    }
}

#[test]
fn tab_tracking_reads_a_folder_by_path_and_counts_an_unchanged_pair_of_tips_once() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    git_success(&local, &["fetch", "origin"]);
    git_success(&local, &["config", "user.name", "Tab Test"]);
    git_success(&local, &["config", "user.email", "tab@example.com"]);
    commit_file(&local, "local", "unpushed", "unpushed");
    let backend = crate::backend::GixBackend;
    let token = CancellationToken::new();
    let diverged = HeadTracking::Tracking {
        branch: "main".into(),
        upstream: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        divergence: Some(UpstreamDivergence {
            ahead: 1,
            behind: 1,
        }),
    };

    let _capture = capture();
    for _ in 0..2 {
        let snapshot = backend.repository_tab_tracking(&local, &token).unwrap();
        assert_eq!(snapshot.tracking, diverged);
        assert_eq!(count(Work::DivergenceWalk), 1);
    }

    let gone = backend
        .repository_tab_tracking(&root.path().join("gone"), &token)
        .unwrap_err();
    assert!(
        matches!(gone.kind(), ErrorKind::Io(std::io::ErrorKind::NotFound)),
        "{gone:?}"
    );
    let not_a_repository = root.path().join("plain");
    fs::create_dir(&not_a_repository).unwrap();
    let plain = backend
        .repository_tab_tracking(&not_a_repository, &token)
        .unwrap_err();
    assert!(
        matches!(plain.kind(), ErrorKind::NotARepository),
        "{plain:?}"
    );
}

#[test]
fn tab_tracking_keeps_clones_with_different_replacements_separate() {
    let (root, remote, local) = tracking_fixture();
    commit_file(&remote, "file", "second", "second");
    commit_file(&remote, "file", "third", "third");
    git_success(&local, &["fetch", "origin"]);
    let other = root.path().join("other");
    git_success(root.path(), &["clone", "-q", "remote", "other"]);
    git_success(&other, &["reset", "--hard", "HEAD~2"]);
    git_success(&other, &["replace", "--graft", "origin/main~1"]);
    let backend = crate::backend::GixBackend;
    let token = CancellationToken::new();
    let read = |dir: &std::path::Path| {
        backend
            .repository_tab_tracking(dir, &token)
            .unwrap()
            .tracking
    };
    let normal = read(&local);
    let uncached = open_repo(&other).head_tracking(&token).unwrap();
    assert_ne!(
        normal, uncached,
        "a local replacement changes the reachable commits"
    );
    assert_eq!(read(&other), uncached);
    let _capture = capture();
    assert_eq!(read(&other), uncached);
    git_success(&other, &["replace", "-d", "origin/main~1"]);
    assert_eq!(read(&other), normal);
    assert_eq!(count(Work::DivergenceWalk), 0);
}

fn replacement_pair(root: &std::path::Path) -> (CommitId, CommitId) {
    init_test_repo(root);
    commit_file(root, "first", "a", "first");
    commit_file(root, "second", "b", "second");
    let tip = |name| CommitId(git_stdout(root, &["rev-parse", name]).into());
    (tip("HEAD"), tip("HEAD~1"))
}

#[test]
fn loose_replacement_changes_divergence_on_an_already_open_handle() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (child, parent) = replacement_pair(root);
    let repo = open_repo(root);
    let token = CancellationToken::new();
    let read = || repo.ref_divergence(&child, &parent, &token).unwrap();
    let _capture = capture();
    let original = read();
    assert_eq!(
        original,
        UpstreamDivergence {
            ahead: 1,
            behind: 0
        }
    );
    assert_eq!(read(), original);
    assert_eq!(count(Work::DivergenceWalk), 1);
    assert_eq!(count(Work::RepositoryReopen), 0);
    git_success(root, &["replace", "--graft", "HEAD"]);
    assert_eq!(
        read(),
        UpstreamDivergence {
            ahead: 1,
            behind: 1
        }
    );
    git_success(root, &["replace", "-d", "HEAD"]);
    assert_eq!(read(), original);
}

#[test]
fn removing_a_packed_replacement_restores_the_original_parent_for_divergence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (child, parent) = replacement_pair(root);
    git_success(root, &["replace", "--graft", "HEAD"]);
    git_success(root, &["pack-refs", "--all"]);
    let repo = open_repo(root);
    let read = || {
        repo.ref_divergence(&child, &parent, &CancellationToken::new())
            .unwrap()
    };
    assert_eq!(read().behind, 1);
    git_success(root, &["replace", "-d", "HEAD"]);
    assert_eq!(read().behind, 0);
}

#[test]
fn changing_use_replace_refs_updates_an_existing_divergence_comparison() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (child, parent) = replacement_pair(root);
    git_success(root, &["replace", "--graft", "HEAD"]);
    let repo = open_repo(root);
    let read = || {
        repo.ref_divergence(&child, &parent, &CancellationToken::new())
            .unwrap()
    };
    assert_eq!(read().behind, 1);
    git_success(root, &["config", "core.useReplaceRefs", "false"]);
    assert_eq!(read().behind, 0);
    git_success(root, &["config", "core.useReplaceRefs", "true"]);
    assert_eq!(read().behind, 1);
}

/// Build the oracle from the generated parent edges, independent of both
/// Git's date heuristic and the gix traversal. The first nine commits are a
/// regression case for two hidden walks counting the shared root as "ahead".
#[test]
fn divergence_matches_generated_reachability_with_clock_skew_and_merges() {
    use crate::repo::{DivergenceCache, divergence::Batch};
    use crate::test_support::{TestRng, open_gix};
    use std::fmt::Write as _;

    for seed in [42, 0x5eed, 0xabad1dea, 0x97e2dc] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        let mut rng = TestRng(seed);
        let mut history = String::new();
        let mut ancestors = Vec::new();
        for i in 0..80 {
            let time = 1_500_000_000
                + 86_400
                    * match i {
                        0 => 40,
                        1 => 20,
                        2..=8 => i - 1,
                        _ => rng.below(50),
                    };
            writeln!(history,"commit refs/heads/n{i:03}\nmark :{}\ncommitter Test <test@example.com> {time} +0000\ndata {}\n{i}",i+1,i.to_string().len()).unwrap();
            let mut reachable = 1u128 << i;
            let first = match i {
                0 => None,
                1 | 2 => Some(0),
                3..=8 => Some(i - 1),
                _ if rng.below(12) == 0 => None,
                _ => Some(rng.below(i)),
            };
            if let Some(parent) = first {
                writeln!(history, "from :{}", parent + 1).unwrap();
                reachable |= ancestors[parent];
                if i > 8 && rng.below(2) == 0 {
                    let other = rng.below(i);
                    if other != parent {
                        writeln!(history, "merge :{}", other + 1).unwrap();
                        reachable |= ancestors[other];
                    }
                }
            }
            history.push('\n');
            ancestors.push(reachable);
        }
        git_with_stdin(root, &["fast-import", "--quiet"], history.as_bytes());
        let ids: Vec<_> = git_stdout(
            root,
            &["for-each-ref", "--format=%(objectname)", "refs/heads"],
        )
        .lines()
        .map(|s| gix::ObjectId::from_hex(s.as_bytes()).unwrap())
        .collect();
        assert_eq!(ids.len(), ancestors.len());
        git_success(root, &["commit-graph", "write", "--reachable"]);
        for graph in ["false", "true"] {
            git_success(root, &["config", "core.commitGraph", graph]);
            let repo = open_gix(root);
            let cache = DivergenceCache::default();
            let token = CancellationToken::new();
            let mut batch = Batch::new(&repo, &cache, Some(&token));
            assert_eq!(
                git_stdout(
                    root,
                    &["rev-list", "--left-right", "--count", "n001...n008"]
                ),
                "1\t7"
            );
            for (i, &a) in ancestors.iter().enumerate() {
                for (j, &b) in ancestors.iter().enumerate() {
                    // Exercise a mixture of cached walks and forced compactions,
                    // including reopening a commit after a second path reaches it.
                    let actual = if j % 4 == 0 {
                        batch.between_with_limit(ids[i], ids[j], 3 + j % 9)
                    } else {
                        batch.between(ids[i], ids[j])
                    }
                    .unwrap();
                    let expected = UpstreamDivergence {
                        ahead: (a & !b).count_ones() as usize,
                        behind: (b & !a).count_ones() as usize,
                    };
                    assert_eq!(actual, expected, "seed={seed} graph={graph} pair={i},{j}");
                }
            }
        }
    }
}

#[test]
fn graphless_divergence_does_not_count_a_common_root_newer_than_both_tips() {
    check_graphless_skew(0);
}

#[test]
fn graphless_divergence_does_not_count_a_long_repainted_common_tail() {
    // The first bounded walk fell back to the date heuristic after 256
    // shared commits, miscounting every one of them as local.
    check_graphless_skew(301);
}

fn graphless_count_with_budget(
    root: &Path,
    from: &str,
    to: &str,
    budget: usize,
) -> UpstreamDivergence {
    use crate::repo::{DivergenceCache, divergence::Batch};
    use crate::test_support::open_gix;
    let repo = open_gix(root);
    let id =
        |name| gix::ObjectId::from_hex(git_stdout(root, &["rev-parse", name]).as_bytes()).unwrap();
    let cache = DivergenceCache::default();
    let mut batch = Batch::new(&repo, &cache, None);
    let tips = (id(from), id(to));
    let counts = batch.between_with_limit(tips.0, tips.1, budget).unwrap();
    assert_eq!(batch.between(tips.0, tips.1).unwrap(), counts);
    counts
}

#[test]
fn graphless_divergence_stays_exact_when_the_shared_walk_exceeds_its_budget() {
    // The full reproducer has 200,002 shared commits. Lower the budget so
    // nine commits exercise the same compaction in the regular test suite.
    let dir = graphless_skew(0);
    let counts = graphless_count_with_budget(dir.path(), "left", "right", 2);
    assert_eq!(
        counts,
        UpstreamDivergence {
            ahead: 1,
            behind: 7
        }
    );
}

#[test]
fn exhausted_graph_budget_does_not_restart_two_unbounded_walks() {
    let dir = graphless_skew(30);
    let _capture = capture();
    let counts = graphless_count_with_budget(dir.path(), "right", "base", 3);
    assert_eq!(
        counts,
        UpstreamDivergence {
            ahead: 7,
            behind: 0
        }
    );
    assert_eq!(count(Work::DivergenceWalk), 1);
}

/// The second parent of the merge is already seven commits behind the first
/// parent, but has a newer timestamp. Both branches reach it.
fn skewed_merge(root: &Path) -> String {
    git_stdout(
        root,
        &[
            "commit-tree",
            "right^{tree}",
            "-p",
            "right",
            "-p",
            "base",
            "-m",
            "merge",
        ],
    )
}

#[test]
fn compacted_walk_excludes_the_redundant_merge_parent_from_both_sides() {
    let dir = graphless_skew(0);
    let root = dir.path();
    let merge = skewed_merge(root);
    let sibling = git_stdout(
        root,
        &[
            "commit-tree",
            "right^{tree}",
            "-p",
            "right",
            "-m",
            "sibling",
        ],
    );
    let counts = graphless_count_with_budget(root, &sibling, &merge, 2);
    assert_eq!(
        counts,
        UpstreamDivergence {
            ahead: 1,
            behind: 1
        }
    );
}

#[test]
fn grafted_walk_excludes_the_redundant_merge_parent_from_the_descendant() {
    use gitcomet_core::domain::CommitId;
    let dir = graphless_skew(0);
    let root = dir.path();
    let merge = skewed_merge(root);
    let base = git_stdout(root, &["rev-parse", "base"]);
    fs::write(root.join(".git/info/grafts"), format!("{base}\n")).unwrap();
    let right = git_stdout(root, &["rev-parse", "right"]);
    let counts = open_repo(root)
        .ref_divergence(
            &CommitId(right.into()),
            &CommitId(merge.into()),
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(
        counts,
        UpstreamDivergence {
            ahead: 0,
            behind: 1
        }
    );
}

#[test]
fn submodule_drift_excludes_the_redundant_merge_parent_from_the_checkout() {
    let dir = graphless_skew(0);
    let root = dir.path();
    let merge = skewed_merge(root);
    let recorded = git_stdout(root, &["rev-parse", "right"]);
    let counts = crate::repo::divergence::uncapped_counts(
        root,
        &merge,
        &recorded,
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(
        counts,
        Some(UpstreamDivergence {
            ahead: 1,
            behind: 0
        })
    );
}

fn graphless_skew(common_ancestors: usize) -> tempfile::TempDir {
    use std::fmt::Write as _;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    git_success(root, &["config", "core.commitGraph", "false"]);
    let mut stream = String::new();
    let fork = common_ancestors + 1;
    for i in 1..=fork + 8 {
        let (branch, time, parent) = match i.checked_sub(fork) {
            None => ("base", 15, i - 1),
            Some(0) => ("base", 40, i - 1),
            Some(1) => ("left", 20, fork),
            Some(2) => ("right", 1, fork),
            Some(offset) => ("right", offset - 1, i - 1),
        };
        writeln!(
            stream,
            "commit refs/heads/{branch}\nmark :{i}\ncommitter Test <test@example.com> {} +0000\ndata 1\nx",
            1_500_000_000 + time
        ).unwrap();
        if parent > 0 {
            writeln!(stream, "from :{parent}").unwrap();
        }
        stream.push('\n');
    }
    git_with_stdin(root, &["fast-import", "--quiet"], stream.as_bytes());
    assert_eq!(
        git_stdout(
            root,
            &["rev-list", "--left-right", "--count", "left...right"]
        ),
        "1\t7"
    );
    dir
}

fn check_graphless_skew(common_ancestors: usize) {
    use gitcomet_core::domain::CommitId;
    let dir = graphless_skew(common_ancestors);
    let root = dir.path();
    let id = |name| CommitId(git_stdout(root, &["rev-parse", name]).into());
    let counts = open_repo(root)
        .ref_divergence(&id("left"), &id("right"), &CancellationToken::new())
        .unwrap();
    assert_eq!(
        counts,
        UpstreamDivergence {
            ahead: 1,
            behind: 7
        }
    );
}

fn branch_with_redundant_merge_parent() -> tempfile::TempDir {
    let dir = graphless_skew(0);
    let root = dir.path();
    let merge = skewed_merge(root);
    git_success(root, &["update-ref", "refs/heads/topic", &merge]);
    git_success(root, &["update-ref", "refs/remotes/origin/main", "right"]);
    git_success(root, &["remote", "add", "origin", "."]);
    git_success(root, &["config", "branch.topic.remote", "origin"]);
    git_success(root, &["config", "branch.topic.merge", "refs/heads/main"]);
    dir
}

fn assert_only_the_merge_is_ahead(root: &std::path::Path) {
    let branches = open_repo(root)
        .list_branches(&CancellationToken::new())
        .unwrap();
    let topic = branches
        .iter()
        .find(|branch| branch.name == "topic")
        .unwrap();
    assert_eq!(
        topic.divergence,
        Some(UpstreamDivergence {
            ahead: 1,
            behind: 0
        })
    );
}

#[test]
fn excluded_fetch_mapping_keeps_the_exact_merge_count_for_an_existing_upstream() {
    let dir = branch_with_redundant_merge_parent();
    git_success(
        dir.path(),
        &["config", "--add", "remote.origin.fetch", "^refs/heads/main"],
    );
    assert_only_the_merge_is_ahead(dir.path());
}

#[test]
fn branch_listing_excludes_the_redundant_parent_in_grafted_history() {
    let dir = branch_with_redundant_merge_parent();
    let root = dir.path();
    let base = git_stdout(root, &["rev-parse", "base"]);
    fs::write(root.join(".git/info/grafts"), format!("{base}\n")).unwrap();
    assert_only_the_merge_is_ahead(root);
}

#[test]
fn branch_listing_excludes_the_redundant_parent_with_reftable_replacements() {
    if !crate::test_support::git_reftable_available() {
        return;
    }
    let dir = branch_with_redundant_merge_parent();
    let root = dir.path();
    git_success(root, &["refs", "migrate", "--ref-format=reftable"]);
    let alternate = git_stdout(root, &["commit-tree", "base^{tree}", "-m", "other"]);
    git_success(root, &["replace", "base", &alternate]);
    assert_only_the_merge_is_ahead(root);
}

#[test]
fn branch_listing_keeps_existing_upstream_excluded_from_future_fetches() {
    let (_root, _remote, local) = tracking_fixture();
    git_success(
        &local,
        &["config", "--add", "remote.origin.fetch", "^refs/heads/main"],
    );
    assert_eq!(
        git_stdout(
            &local,
            &["for-each-ref", "--format=%(upstream)", "refs/heads/main"]
        ),
        "refs/remotes/origin/main"
    );
    let branches = open_repo(&local)
        .list_branches(&CancellationToken::new())
        .unwrap();
    let main = branches.iter().find(|b| b.name == "main").unwrap();
    assert_eq!(main.divergence, Some(UpstreamDivergence::default()));
    assert_eq!(
        main.upstream,
        Some(Upstream {
            remote: "origin".into(),
            branch: "main".into()
        })
    );
}
