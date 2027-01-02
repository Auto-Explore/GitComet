//! Share Gitoxide's reachability answers across the tips of a submodule.
//! Never expose a partial result. Git remains the fallback for repositories
//! using grafts, missing objects and histories without a usable index.
use crate::refs;
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::ByteSlice as _;
use gix::commitgraph::Position;
use std::collections::HashSet;
use std::path::Path;

pub(super) const HEADS: &[u8] = b"refs/heads/";
pub(super) const REMOTES: &[u8] = b"refs/remotes/";
pub(super) const TAGS: &[u8] = b"refs/tags/";

pub(super) type RefNames = Vec<(String, String)>;

/// Stop on the first branch. For publication, collect every matching tag
/// with its original object id for comparison against ls-remote.
pub(super) fn find(
    workdir: &Path,
    commit: &CommitId,
    namespaces: &[&[u8]],
    collect_tags: bool,
) -> Result<Option<RefNames>> {
    let cancellation = gitcomet_core::git_operation::current()
        .map(|op| op.cancellation().clone())
        .unwrap_or_default();
    cancellation.check_cancelled()?;
    let found = try_find(workdir, commit, namespaces, collect_tags, &cancellation);
    cancellation.check_cancelled()?;
    Ok(found)
}

fn open_for_containment(workdir: &Path) -> gix::Result<gix::Repository> {
    // The superproject is canonicalized at open. Its child may itself
    // be a link. Resolve it once, before enumerating loose references.
    let path = gitcomet_core::path_utils::canonicalize_or_original(workdir.to_owned());
    crate::open::open_worktree_repo(&path)
}

fn try_find(
    workdir: &Path,
    commit: &CommitId,
    namespaces: &[&[u8]],
    collect_tags: bool,
    cancellation: &CancellationToken,
) -> Option<RefNames> {
    let repo = open_for_containment(workdir).ok()?;
    let target = super::super::object_id_from_commit_id(commit, repo.object_hash())?;
    if refs::requires_git_history(&repo, Some(cancellation)).ok()? {
        return None;
    }
    let index = repo.commit_graph_if_enabled().ok()?;
    let mut graph = repo.revision_graph_with_commit_graph(index.as_ref()).ok()?;
    // In a large graphless checkout, rejecting a single tip can decode its
    // entire history without a chance to check the operation's cancellation.
    if graph.commit_graph().is_none() && repo.objects.packed_object_count().ok()? > 100_000 {
        return None;
    }
    find_in_graph(
        &repo,
        target,
        namespaces,
        collect_tags,
        cancellation,
        index.as_ref(),
        &mut graph,
    )
}

fn find_in_graph(
    repo: &gix::Repository,
    target: gix::ObjectId,
    namespaces: &[&[u8]],
    collect_tags: bool,
    cancellation: &CancellationToken,
    index: Option<&gix::commitgraph::Graph>,
    graph: &mut gix::revwalk::Graph<'_, '_, gix::revwalk::graph::Commit<()>>,
) -> Option<RefNames> {
    let mut query = repo.contains_target(target, graph).ok()?;
    let indexed = index.and_then(|g| Some((g, g.lookup(target)?)));
    let mut seen = HashSet::new();
    let view = refs::view_cancellable(repo, cancellation).ok()?;
    let mut found = Vec::new();
    for &prefix in namespaces {
        for reference in view.prefixed(prefix).ok()? {
            cancellation.check_cancelled().ok()?;
            let mut reference = reference.ok()?;
            let raw = match reference.try_id() {
                Some(id) => id.detach(),
                None => reference.follow_to_object().ok()?.detach(),
            };
            let reaches = if prefix != TAGS
                && let Some((index, pos)) = indexed
            {
                indexed_branch_contains(repo, index, pos, raw, &mut seen, cancellation)?
            } else if let Ok(reaches) = query.is_reachable_from(raw) {
                reaches
            } else {
                // Retry annotated tags after peeling. Retain the original
                // object ID for comparison with the remote advertisement.
                let peeled = reference.peel_to_id().ok()?.detach();
                if repo.find_header(peeled).ok()?.kind() != gix::object::Kind::Commit {
                    continue;
                }
                if peeled == raw {
                    return None;
                }
                query.is_reachable_from(peeled).ok()?
            };
            if reaches {
                found.push((
                    reference.name().as_bstr().to_str().ok()?.to_owned(),
                    raw.to_string(),
                ));
                if prefix != TAGS || !collect_tags {
                    return Some(found);
                }
            }
        }
    }
    Some(found)
}

/// Publication and checkout safety only need the first matching branch.
/// Walk the on-disk edges directly so a distant target does not allocate
/// a decoded commit and a query frame for every ancestor. A negative answer
/// exhausts the stack, so later branches can skip the same positions.
fn indexed_branch_contains(
    repo: &gix::Repository,
    index: &gix::commitgraph::Graph,
    target: Position,
    tip: gix::ObjectId,
    seen: &mut HashSet<Position>,
    cancellation: &CancellationToken,
) -> Option<bool> {
    let mut pending = Vec::new();
    if let Some(pos) = index.lookup(tip) {
        pending.push(pos);
    } else {
        // A fetch can leave a short prefix outside the graph. The target
        // is indexed, so we only need the positions where each path enters it.
        let prefix = repo
            .rev_walk([tip])
            .use_commit_graph(false)
            .selected(|id| {
                if let Some(pos) = index.lookup(id) {
                    pending.push(pos);
                    return false;
                }
                true
            })
            .ok()?;
        for (i, commit) in prefix.enumerate() {
            cancellation.check_cancelled().ok()?;
            commit.ok()?;
            // Leave long unindexed histories to Git, as for graphless repos.
            if i >= 4096 {
                return None;
            }
        }
    }
    let minimum = index.commit_at(target).ancestry_generation().ok()?;
    let limit = index.num_commits();
    while let Some(pos) = pending.pop() {
        cancellation.check_cancelled().ok()?;
        if pos == target {
            return Some(true);
        }
        let commit = index.commit_at(pos);
        // Use the generation order shared by the whole graph chain.
        // In particular, raw commit timestamps are not ancestry bounds.
        if let Some(minimum) = minimum
            && let Some(key) = commit.ancestry_generation().ok()?
            && key.compare(minimum).is_some_and(|order| !order.is_gt())
        {
            continue;
        }
        if !seen.insert(pos) {
            continue;
        }
        for parent in commit.iter_parents() {
            let parent = parent.ok()?;
            if parent.0 >= limit {
                return None;
            }
            pending.push(parent);
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        TestRng, git_reftable_available, git_stdout, git_success, init_test_repo,
    };

    #[test]
    fn reftable_replacement_must_not_let_an_unreachable_tag_hide_checkout_risk() {
        if !git_reftable_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::test_support::init_reftable_test_repo(root);
        git_success(root, &["commit", "--allow-empty", "-m", "first"]);
        let first = CommitId(git_stdout(root, &["rev-parse", "HEAD"]).into());
        git_success(root, &["commit", "--allow-empty", "-m", "second"]);
        git_success(root, &["tag", "-a", "release", "-m", "release"]);
        git_success(root, &["checkout", "--detach"]);
        git_success(root, &["branch", "-D", "main"]);
        let referenced = || super::super::commit_is_referenced(root, &first).unwrap();
        assert!(referenced());
        git_success(root, &["replace", "--graft", "HEAD"]);
        assert!(!referenced());
        git_success(root, &["replace", "-d", "HEAD"]);
        assert!(referenced());
    }

    fn check_indexed_branches(setup: impl FnOnce(&Path)) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        git_success(root, &["config", "core.commitGraph", "true"]);
        for message in ["base", "recorded", "next", "published"] {
            git_success(root, &["commit", "--allow-empty", "-m", message]);
        }
        let target =
            gix::ObjectId::from_hex(git_stdout(root, &["rev-parse", "HEAD~2"]).as_bytes()).unwrap();
        git_success(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git_success(root, &["commit-graph", "write", "--reachable"]);
        setup(root);
        let repo = crate::test_support::open_gix(root);
        let index = repo.commit_graph_if_enabled().unwrap().unwrap();
        let mut graph = repo.revision_graph_with_commit_graph(Some(&index)).unwrap();
        let found = find_in_graph(
            &repo,
            target,
            &[REMOTES],
            false,
            &CancellationToken::new(),
            Some(&index),
            &mut graph,
        )
        .unwrap();
        assert_eq!(
            found,
            [(
                "refs/remotes/origin/main".to_owned(),
                git_stdout(root, &["rev-parse", "refs/remotes/origin/main"])
            )]
        );
        assert_eq!(
            graph.len(),
            1,
            "only the target needs a decoded commit in the revision graph"
        );
    }

    #[test]
    fn indexed_branch_containment_does_not_materialize_each_ancestor() {
        check_indexed_branches(|_| {});
    }

    fn publish_merge(root: &Path, second_parent: bool) {
        let side = git_stdout(
            root,
            &["commit-tree", "HEAD^{tree}", "-p", "HEAD~3", "-m", "side"],
        );
        let (a, b) = if second_parent {
            (side.as_str(), "HEAD")
        } else {
            ("HEAD", side.as_str())
        };
        let merged = git_stdout(
            root,
            &[
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                a,
                "-p",
                b,
                "-m",
                "merged",
            ],
        );
        git_success(root, &["update-ref", "refs/remotes/origin/main", &merged]);
        git_success(
            root,
            &["commit-graph", "write", "--reachable", "--split=no-merge"],
        );
    }

    #[test]
    fn indexed_branch_containment_follows_first_merge_parent_by_position() {
        check_indexed_branches(|root| publish_merge(root, false));
    }

    #[test]
    fn indexed_branch_containment_follows_second_merge_parent_by_position() {
        check_indexed_branches(|root| publish_merge(root, true));
    }

    #[test]
    fn indexed_branch_containment_skips_an_older_remote_without_losing_the_index() {
        check_indexed_branches(|root| {
            git_success(
                root,
                &["update-ref", "refs/remotes/origin/earlier", "HEAD~3"],
            );
        });
    }

    #[test]
    fn indexed_branch_containment_resumes_below_a_fresh_tip() {
        check_indexed_branches(|root| {
            git_success(root, &["commit", "--allow-empty", "-m", "fresh"]);
            git_success(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        });
    }

    #[test]
    fn indexed_branch_containment_resumes_below_multiple_fetched_commits() {
        check_indexed_branches(|root| {
            for i in 0..5 {
                git_success(
                    root,
                    &["commit", "--allow-empty", "-m", &format!("fetched-{i}")],
                );
            }
            git_success(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        });
    }

    #[test]
    fn indexed_branch_containment_prunes_a_newer_divergent_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        git_success(root, &["config", "core.commitGraph", "true"]);
        git_success(root, &["config", "commitGraph.generationVersion", "2"]);
        let commit = |timestamp: u64| {
            let output = crate::test_support::git_command()
                .arg("-C")
                .arg(root)
                .env("GIT_COMMITTER_DATE", format!("{timestamp} +0000"))
                .args(["commit", "--allow-empty", "-m", "step"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            gix::ObjectId::from_hex(git_stdout(root, &["rev-parse", "HEAD"]).as_bytes()).unwrap()
        };
        commit(1_500_000_000);
        commit(1_500_000_001);
        let tip = commit(1_500_000_002);
        git_success(root, &["checkout", "-b", "side", "HEAD~2"]);
        let target = commit(1_600_000_000);
        git_success(root, &["commit-graph", "write", "--reachable"]);
        let repo = crate::test_support::open_gix(root);
        let index = repo.commit_graph_if_enabled().unwrap().unwrap();
        assert!(index.generation_order().uses_corrected_commit_dates());
        let mut seen = HashSet::new();
        assert_eq!(
            indexed_branch_contains(
                &repo,
                &index,
                index.lookup(target).unwrap(),
                tip,
                &mut seen,
                &CancellationToken::new()
            ),
            Some(false)
        );
        assert!(
            seen.is_empty(),
            "the corrected date rules out the tip before traversing any edge"
        );
    }

    #[cfg(unix)]
    fn check_linked_directory(link_parent: bool) {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        let root = top.join("project/child");
        std::fs::create_dir_all(&root).unwrap();
        init_test_repo(&root);
        git_success(&root, &["commit", "--allow-empty", "-m", "published"]);
        git_success(&root, &["tag", "release"]);
        let id = git_stdout(&root, &["rev-parse", "HEAD"]);
        let link = top.join("link");
        let workdir = if link_parent {
            std::os::unix::fs::symlink(top.join("project"), &link).unwrap();
            link.join("child")
        } else {
            std::os::unix::fs::symlink(&root, &link).unwrap();
            link
        };
        let repo = open_for_containment(&workdir).unwrap();
        assert_eq!(
            repo.git_dir(),
            root.join(".git").canonicalize().unwrap(),
            "a loose ref lookup must not traverse the symlink for every tag"
        );
        let matches = find(&workdir, &CommitId(id.clone().into()), &[TAGS], true)
            .unwrap()
            .unwrap();
        assert_eq!(matches, [("refs/tags/release".to_owned(), id)]);
    }

    #[cfg(unix)]
    #[test]
    fn loose_tag_lookups_resolve_a_linked_child_once() {
        check_linked_directory(false);
    }

    #[cfg(unix)]
    #[test]
    fn loose_tag_lookups_resolve_a_linked_ancestor_once() {
        check_linked_directory(true);
    }

    #[test]
    fn generated_tag_queries_match_git_including_annotated_object_ids() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        let mut rng = TestRng(0xdac0ffee);
        let mut ids = Vec::new();
        for n in 0..10 {
            git_success(
                root,
                &["commit", "--allow-empty", "-m", &format!("commit-{n}")],
            );
            ids.push(CommitId(git_stdout(root, &["rev-parse", "HEAD"]).into()));
        }
        for n in 0..18 {
            let tip = ids[rng.below(ids.len())].as_ref();
            let name = format!("release/{n:02}");
            let flags = if n % 2 == 0 {
                vec!["tag", "-a", "-m", "release", &name, tip]
            } else {
                vec!["tag", &name, tip]
            };
            git_success(root, &flags);
        }
        git_success(root, &["tag", "tree", "HEAD^{tree}"]);
        git_success(root, &["tag", "-a", "nested", "-m", "nested", "release/00"]);
        for packed in [false, true] {
            if packed {
                git_success(root, &["pack-refs", "--all"]);
                git_success(root, &["commit-graph", "write", "--reachable"]);
            }
            for id in &ids {
                let actual = find(root, id, &[TAGS], true)
                    .unwrap()
                    .expect("native query");
                let expected = super::super::refs_containing(root, id, "refs/tags").unwrap();
                assert_eq!(actual, expected, "target {id}, packed={packed}");
            }
        }
    }
}
