use super::*;
use std::path::PathBuf;

fn base(name: &str) -> MergeBase {
    MergeBase {
        name: name.to_owned(),
        commit: CommitId("b".into()),
    }
}

fn worktree(branch: Option<&str>, head: Option<&str>) -> Worktree {
    Worktree {
        path: PathBuf::from("/w"),
        bare: false,
        head: head.map(|head| CommitId(head.into())),
        branch: branch.map(str::to_owned),
        detached: branch.is_none(),
        last_activity: None,
    }
}

fn unasked(_: &CommitId) -> Option<HeadRelation> {
    panic!("the branch or head settles it")
}

#[test]
fn a_worktree_on_the_bases_local_branch_is_the_base_whatever_its_head() {
    let on_main = worktree(Some("main"), Some("a"));
    assert_eq!(
        worktree_merge_state(&on_main, &base("origin/main"), unasked),
        WorktreeMergeState::Base
    );
    assert_eq!(
        worktree_merge_state(&on_main, &base("main"), unasked),
        WorktreeMergeState::Base
    );
    let on_originals = worktree(Some("originals"), Some("a"));
    assert_eq!(base("originals").local_branch(), "originals");
    assert_eq!(
        worktree_merge_state(&on_originals, &base("main"), |_| Some(
            HeadRelation::Diverged
        )),
        WorktreeMergeState::NotMerged
    );
}

#[test]
fn a_worktree_without_a_commit_is_unknown_without_asking_git() {
    assert_eq!(
        worktree_merge_state(&worktree(Some("topic"), None), &base("main"), unasked),
        WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoCommit)
    );
}

#[test]
fn the_heads_relation_decides_every_other_worktree() {
    let topic = worktree(Some("topic"), Some("a"));
    let detached = worktree(None, Some("a"));
    let cases = [
        (
            Some(HeadRelation::OnBaseLine),
            WorktreeMergeState::NothingToMerge,
        ),
        (
            Some(HeadRelation::MergedIn),
            WorktreeMergeState::MergedViaMergeCommit {
                into: "origin/main".to_owned(),
            },
        ),
        (Some(HeadRelation::Diverged), WorktreeMergeState::NotMerged),
        (
            None,
            WorktreeMergeState::Unknown(WorktreeMergeUnknown::GitFailed),
        ),
    ];
    for (relation, expected) in cases {
        for worktree in [&topic, &detached] {
            let state = worktree_merge_state(worktree, &base("origin/main"), |head| {
                assert_eq!(head, &CommitId("a".into()));
                relation
            });
            assert_eq!(state, expected, "{relation:?} for {worktree:?}");
        }
    }
}
