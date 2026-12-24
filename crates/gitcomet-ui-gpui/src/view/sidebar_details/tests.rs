use super::*;
use gitcomet_core::domain::{
    Branch, RemoteBranch, RepoSpec, StashEntry, Tag, Upstream, UpstreamDivergence, Worktree,
    WorktreeDirtySummary,
};

const WORKDIR: &str = "/tmp/details-repo";

fn repo() -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from(WORKDIR),
        },
    );
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![
        Branch {
            name: "main".into(),
            target: CommitId("a".into()),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
        Branch {
            name: "feat".into(),
            target: CommitId("b".into()),
            upstream: Some(Upstream {
                remote: "origin".into(),
                branch: "feat".into(),
            }),
            divergence: Some(UpstreamDivergence {
                ahead: 1,
                behind: 0,
            }),
            publication: Default::default(),
            committed_at: None,
        },
        Branch {
            name: "lone".into(),
            target: CommitId("c".into()),
            upstream: None,
            divergence: None,
            publication: gitcomet_core::domain::BranchPublication::Unpushed { commits: 3 },
            committed_at: None,
        },
    ]));
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree(WORKDIR, Some("main"), false),
        worktree("/tmp/wt-feat", Some("feat"), false),
        worktree("/tmp/wt-gone", None, true),
    ]));
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: PathBuf::from("/tmp/wt-feat"),
        added: 1,
        modified: 2,
        ..Default::default()
    }]));
    repo
}

fn worktree(path: &str, branch: Option<&str>, missing: bool) -> Worktree {
    Worktree {
        bare: false,
        path: PathBuf::from(path),
        head: None,
        branch: branch.map(Into::into),
        detached: branch.is_none(),
        last_activity: None,
        missing,
        locked: None,
    }
}

fn worktree_row(path: &str, branch: Option<&str>, is_active: bool) -> BranchSidebarRow {
    BranchSidebarRow::WorktreeItem {
        path: PathBuf::from(path),
        branch: branch.map(SharedString::from),
        detached: branch.is_none(),
        is_active,
    }
}

fn branch_row(target: BranchMenuTarget, is_head: bool, is_upstream: bool) -> BranchSidebarRow {
    BranchSidebarRow::Branch {
        name: target.display_name().into(),
        section: target.section(),
        target,
        depth: 0,
        muted: false,
        divergence_ahead: None,
        divergence_behind: None,
        upstream: Default::default(),
        is_head,
        is_upstream,
        committed_at: None,
    }
}

fn details(repo: &RepoState, row: &BranchSidebarRow) -> Vec<DetailLine> {
    let checkouts = WorktreeCheckouts::new(repo, std::slice::from_ref(repo));
    let worktree = WorktreeFacts::for_row(repo, &checkouts, row);
    item_details(repo, row, worktree.as_ref(), &checkouts)
        .expect("the row has details")
        .to_vec()
}

#[test]
fn a_worktree_says_where_it_is_how_its_branch_tracks_and_what_changed() {
    let repo = repo();
    assert_eq!(
        details(&repo, &worktree_row("/tmp/wt-feat", Some("feat"), false)),
        [
            DetailLine::Folder(PathBuf::from("/tmp/wt-feat")),
            DetailLine::Upstream(UpstreamFact::Tracks {
                name: "origin/feat".into(),
                ahead: 1,
                behind: 0,
            }),
            DetailLine::Changes,
            DetailLine::Actions(vec![DetailAction::OpenInNewTab(PathBuf::from(
                "/tmp/wt-feat"
            ))]),
        ]
    );
    // This tab's own worktree opens no tab, and clean has no changes line.
    assert_eq!(
        details(&repo, &worktree_row(WORKDIR, Some("main"), true)),
        [
            DetailLine::Folder(PathBuf::from(WORKDIR)),
            DetailLine::Upstream(UpstreamFact::None { unpushed: 0 }),
        ]
    );
    // A missing folder says so first and offers only its removal.
    assert_eq!(
        details(&repo, &worktree_row("/tmp/wt-gone", None, false)),
        [
            DetailLine::MissingFolder,
            DetailLine::Folder(PathBuf::from("/tmp/wt-gone")),
            DetailLine::Actions(vec![DetailAction::RemoveWorktree {
                path: PathBuf::from("/tmp/wt-gone"),
                branch: None,
            }]),
        ]
    );
}

#[test]
fn a_branch_says_its_upstream_where_it_is_checked_out_and_how_to_get_it() {
    let repo = repo();
    assert_eq!(
        details(
            &repo,
            &branch_row(BranchMenuTarget::local("main"), true, false)
        ),
        [DetailLine::Upstream(UpstreamFact::None { unpushed: 0 })],
        "the current branch has nothing to check out"
    );
    assert_eq!(
        details(
            &repo,
            &branch_row(BranchMenuTarget::local("feat"), false, false)
        ),
        [
            DetailLine::Upstream(UpstreamFact::Tracks {
                name: "origin/feat".into(),
                ahead: 1,
                behind: 0,
            }),
            DetailLine::CheckedOutIn(PathBuf::from("/tmp/wt-feat")),
            DetailLine::Actions(vec![DetailAction::OpenWorktree(PathBuf::from(
                "/tmp/wt-feat"
            ))]),
        ]
    );
    assert_eq!(
        details(
            &repo,
            &branch_row(BranchMenuTarget::local("lone"), false, false)
        ),
        [
            DetailLine::Upstream(UpstreamFact::None { unpushed: 3 }),
            DetailLine::Actions(vec![DetailAction::Checkout("lone".into())]),
        ]
    );
    assert_eq!(
        details(
            &repo,
            &branch_row(BranchMenuTarget::remote("origin", "feat"), false, true)
        ),
        [
            DetailLine::Remote("origin".into()),
            DetailLine::TrackedBy("main".into()),
            DetailLine::Actions(vec![DetailAction::CheckoutRemote {
                remote: "origin".into(),
                branch: "feat".into(),
            }]),
        ]
    );
}

#[test]
fn stashes_submodules_and_tags_keep_to_their_ref_and_state() {
    let repo = repo();
    let made = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let stash = crate::view::test_support::stash_target(2, "5a5", "On main: wip", Some(made));
    assert_eq!(
        details(
            &repo,
            &BranchSidebarRow::StashItem {
                stash: stash.clone(),
                title: "wip".into(),
                branch: None,
            }
        ),
        [
            DetailLine::Stash {
                index: 2,
                id: CommitId("5a5".into()),
            },
            // The full date gets a line of its own, so it is never cut.
            DetailLine::Date(made),
            DetailLine::MadeOn(None),
            DetailLine::Actions(vec![
                DetailAction::ApplyStash(stash.clone()),
                DetailAction::PopStash(stash)
            ]),
        ]
    );
    let submodule =
        |status, recorded: &str, checked_out: Option<&str>| BranchSidebarRow::SubmoduleItem {
            path: PathBuf::from("vendor/lib"),
            status,
            recorded_head: CommitId(recorded.into()),
            checked_out_head: checked_out.map(|id| CommitId(id.into())),
            branch: None,
            nested: false,
            sync: None,
        };
    assert_eq!(
        details(
            &repo,
            &submodule(SubmoduleStatus::NotInitialized, "1111", None)
        ),
        [
            DetailLine::SubmoduleStatus(SubmoduleStatus::NotInitialized),
            DetailLine::Recorded(CommitId("1111".into())),
            DetailLine::Actions(vec![DetailAction::LoadSubmodule(PathBuf::from(
                "vendor/lib"
            ))]),
        ]
    );
    assert_eq!(
        details(
            &repo,
            &submodule(SubmoduleStatus::HeadMismatch, "1111", Some("2222"))
        ),
        [
            DetailLine::SubmoduleStatus(SubmoduleStatus::HeadMismatch),
            DetailLine::Recorded(CommitId("1111".into())),
            DetailLine::CheckedOut {
                id: CommitId("2222".into()),
                branch: None,
            },
            DetailLine::Actions(vec![
                DetailAction::OpenSubmodule(PathBuf::from(WORKDIR).join("vendor/lib")),
                DetailAction::UpdateToRecordedCommit(PathBuf::from("vendor/lib")),
            ]),
        ]
    );
    // The guarded update reaches first-level submodules only.
    let nested = BranchSidebarRow::SubmoduleItem {
        path: PathBuf::from("vendor/lib"),
        status: SubmoduleStatus::HeadMismatch,
        recorded_head: CommitId("1111".into()),
        checked_out_head: Some(CommitId("2222".into())),
        branch: None,
        nested: true,
        sync: None,
    };
    assert!(details(&repo, &nested).contains(&DetailLine::Actions(vec![
        DetailAction::OpenSubmodule(PathBuf::from(WORKDIR).join("vendor/lib")),
        DetailAction::CheckOutRecordedCommit(PathBuf::from("vendor/lib")),
    ])));
    // A conflicted pointer records no commit and can be neither opened nor loaded.
    assert_eq!(
        details(
            &repo,
            &submodule(SubmoduleStatus::MergeConflict, "0000", None)
        ),
        [DetailLine::SubmoduleStatus(SubmoduleStatus::MergeConflict)]
    );
    assert_eq!(
        details(
            &repo,
            &BranchSidebarRow::TagItem {
                name: "v1".into(),
                target: CommitId("7a9".into()),
                created: Some(made),
            }
        ),
        [
            DetailLine::Commit(CommitId("7a9".into())),
            DetailLine::Date(made)
        ]
    );
    assert!(
        item_details(
            &repo,
            &BranchSidebarRow::SectionSpacer,
            None,
            &Default::default()
        )
        .is_none()
    );
}

#[test]
fn dropping_an_identical_stash_does_not_transfer_open_actions_to_its_survivor() {
    let mut repo = repo();
    let entries = |count: usize| {
        Loadable::Ready(Arc::new(
            (0..count)
                .map(|index| StashEntry {
                    index,
                    id: CommitId("abc".into()),
                    message: "same".into(),
                    created_at: None,
                })
                .collect::<Vec<_>>(),
        ))
    };
    repo.stashes = entries(2);
    let stash = repo.stash_targets().last().unwrap();
    let row = BranchSidebarRow::StashItem {
        stash,
        title: "same".into(),
        branch: None,
    };
    let key = SharedString::from("tree:stash");
    let toggle = DetailsToggle::for_row(0, &key, &row).unwrap();
    let mut open = OpenDetails::default();
    open.set(&repo, key.clone(), toggle.owner, true);
    open.prune(&repo, &[]);
    assert!(open.is_open(&repo, &key));
    repo.stashes = entries(1);
    repo.stashes_rev += 1;
    repo.branch_sidebar_rev += 1;
    open.prune(&repo, &[]);
    assert!(!open.is_open(&repo, &key));
}

#[test]
fn a_checkout_without_the_submodule_keeps_its_details_open_in_the_other_tab() {
    let mut main = repo();
    main.common_dir = Some(main.spec.workdir.join(".git").into());
    let mut linked = main.clone();
    linked.id = RepoId(2);
    linked.spec.workdir = "/tmp/details-linked".into();
    linked.submodules = Loadable::Ready(Arc::default());
    let path = PathBuf::from("vendor/lib");
    main.submodules = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Submodule {
        path: path.clone(),
        recorded_head: CommitId("abc".into()),
        checked_out_head: None,
        status: SubmoduleStatus::NotInitialized,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }]));
    let mut open = OpenDetails::default();
    let key = "tree:submodule:vendor/lib";
    open.set(&main, key.into(), DetailsOwner::Submodule(path), true);
    open.prune(&linked, std::slice::from_ref(&main));
    assert!(open.is_open(&main, key));
    main.submodules = Loadable::Ready(Arc::default());
    open.prune(&main, &[linked]);
    assert!(!open.is_open(&main, key));
}

#[test]
fn entries_of_gone_items_are_dropped_and_unloaded_lists_keep_theirs() {
    let mut repo = repo();
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: CommitId("5a5".into()),
        message: "wip".into(),
        created_at: None,
    }]));
    repo.tags = Loadable::Ready(Arc::new(vec![Tag {
        name: "v1".into(),
        target: CommitId("7a9".into()),
        created: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".into(),
        name: "feat".into(),
        target: CommitId("b".into()),
    }]));
    repo.submodules = Loadable::Loading;
    let mut open = OpenDetails::default();
    for (key, owner) in [
        (
            "tree:stash",
            DetailsOwner::Stash(repo.stash_targets().next().unwrap()),
        ),
        ("tree:tag", DetailsOwner::Tag("v1".into())),
        (
            "tree:remote",
            DetailsOwner::Branch(BranchMenuTarget::remote("origin", "feat")),
        ),
        (
            "tree:submodule",
            DetailsOwner::Submodule(PathBuf::from("vendor/lib")),
        ),
    ] {
        open.set(&repo, key.into(), owner, true);
    }
    open.prune(&repo, &[]);
    assert_eq!(open.open_keys(&repo).len(), 4, "every item is there");

    let revision = open.revision;
    repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.stashes_rev += 1;
    repo.remote_branches_rev += 1;
    open.prune(&repo, &[]);
    assert_eq!(
        open.open_keys(&repo),
        ["tree:submodule", "tree:tag"],
        "the popped stash and the deleted remote branch go; the submodules \
         not loaded yet keep theirs"
    );
    assert!(open.revision > revision, "a rebuild follows");
}
