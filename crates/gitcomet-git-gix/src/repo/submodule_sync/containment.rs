//! Share Gitoxide's reachability answers across the tips of a submodule.
//! Never expose a partial result. Git remains the fallback for repositories
//! using grafts, missing objects and histories without a usable index.
use crate::refs;
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::ByteSlice as _;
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

fn try_find(
    workdir: &Path,
    commit: &CommitId,
    namespaces: &[&[u8]],
    collect_tags: bool,
    cancellation: &CancellationToken,
) -> Option<RefNames> {
    let repo = crate::open::open_worktree_repo(workdir).ok()?;
    let target = super::super::object_id_from_commit_id(commit, repo.object_hash())?;
    if refs::requires_git_history(&repo, Some(cancellation)).ok()? {
        return None;
    }
    let mut graph = repo.revision_graph().ok()?;
    // In a large graphless checkout, rejecting a single tip can decode its
    // entire history without a chance to check the operation's cancellation.
    if graph.commit_graph().is_none() && repo.objects.packed_object_count().ok()? > 100_000 {
        return None;
    }
    let mut query = repo.contains_target(target, &mut graph).ok()?;
    let view = refs::view_cancellable(&repo, cancellation).ok()?;
    let mut found = Vec::new();
    for &prefix in namespaces {
        for reference in view.prefixed(prefix).ok()? {
            cancellation.check_cancelled().ok()?;
            let mut reference = reference.ok()?;
            let raw = match reference.try_id() {
                Some(id) => id.detach(),
                None => reference.follow_to_object().ok()?.detach(),
            };
            // The common case is a commit, including lightweight tags.
            // Ask once to avoid a second commit-graph lookup for every tip.
            // Query supports reuse after an error, such as a tag object.
            let reaches = match query.is_reachable_from(raw) {
                Ok(reaches) => reaches,
                Err(_) => {
                    let peeled = reference.peel_to_id().ok()?.detach();
                    if repo.find_header(peeled).ok()?.kind() != gix::object::Kind::Commit {
                        continue;
                    }
                    if peeled == raw {
                        return None;
                    }
                    query.is_reachable_from(peeled).ok()?
                }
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
        git_success(root, &["init", "--ref-format=reftable", "-b", "main"]);
        init_test_repo(root);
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
