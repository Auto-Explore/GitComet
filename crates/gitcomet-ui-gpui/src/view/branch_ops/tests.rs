use super::{
    ALREADY_PUBLISHED, CURRENT_BRANCH, NOTHING_TO_PUSH, Offer, UP_TO_DATE, commit_actions,
    fast_forward, push_branch,
};
use crate::view::mod_helpers::REPOSITORY_LOADING_REASON;
use gitcomet_core::branch_ops::BRANCH_CHANGED;
use gitcomet_core::branch_ops::{DIVERGED, NO_UPSTREAM, REMOTE_AHEAD, UPSTREAM_GONE};
use gitcomet_core::domain::RepoSpec;
use gitcomet_core::domain::{Branch, CommitId};
use gitcomet_core::domain::{
    Commit, LogPage, Remote, RemoteBranch, Upstream, UpstreamDivergence, Worktree,
};
use gitcomet_state::model::RepoId;
use gitcomet_state::model::{Loadable, RepoState};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

fn id(c: char) -> CommitId {
    CommitId(c.to_string().repeat(40).into())
}

fn branch(name: &str, tip: char, upstream: Option<&str>, ahead: usize, behind: usize) -> Branch {
    Branch {
        name: name.into(),
        target: id(tip),
        upstream: upstream.map(|branch| Upstream {
            remote: "origin".into(),
            branch: branch.into(),
        }),
        divergence: upstream.map(|_| UpstreamDivergence { ahead, behind }),
        publication: Default::default(),
        committed_at: None,
    }
}

fn commit(c: char, parent: Option<char>) -> Commit {
    Commit {
        id: id(c),
        parent_ids: parent.map(id).into_iter().collect(),
        summary: "".into(),
        author: "".into(),
        time: SystemTime::UNIX_EPOCH,
    }
}

/// `main` (checked out, history a ← b ← c ← d, `origin/main` at b) and other
/// branches in every state the menus distinguish.
fn repo() -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/ws/main"),
        },
    );
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main", 'd', Some("main"), 2, 0),
        branch("behind", 'a', Some("behind"), 0, 2),
        branch("ahead", 'c', Some("ahead"), 1, 0),
        branch("diverged", 'c', Some("diverged"), 1, 1),
        branch("current", 'a', Some("current"), 0, 0),
        branch("pending", 'a', Some("pending"), 0, 1),
        branch("fresh", 'a', None, 0, 0),
        branch("held", 'a', Some("held"), 0, 1),
    ]));
    let tracking = |name: &str, tip| RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: id(tip),
    };
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        tracking("main", 'b'),
        tracking("behind", 'c'),
        tracking("ahead", 'b'),
        tracking("diverged", 'e'),
        tracking("current", 'a'),
        tracking("held", 'b'),
    ]));
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    }]));
    repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
        path: PathBuf::from("/tmp/ws/held"),
        bare: false,
        head: None,
        branch: Some("held".into()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![
            commit('d', Some('c')),
            commit('c', Some('b')),
            commit('b', Some('a')),
            commit('a', None),
        ],
        next_cursor: None,
    }));
    repo
}

fn reason<T: std::fmt::Debug>(offer: Offer<T>) -> String {
    offer.unwrap_err().to_string()
}

#[test]
fn fast_forward_names_why_it_cannot_run() {
    let repo = repo();
    let ff = |name, fetch| fast_forward(&repo, name, fetch);
    let request = ff("behind", false).unwrap();
    assert_eq!(request.expected_tip, id('a'));
    assert!(!request.fetch);
    assert!(ff("behind", true).unwrap().fetch);

    assert_eq!(reason(ff("main", false)), CURRENT_BRANCH);
    assert_eq!(reason(ff("diverged", false)), DIVERGED);
    assert!(
        ff("diverged", true).is_ok(),
        "the remote may have merged our tip"
    );
    for fetch in [true, false] {
        assert_eq!(
            ff("held", fetch).unwrap().expected_worktree,
            Some(PathBuf::from("/tmp/ws/held"))
        );
    }
    assert_eq!(reason(ff("fresh", true)), NO_UPSTREAM);
    assert_eq!(reason(ff("pending", false)), UPSTREAM_GONE);
    assert!(ff("pending", true).is_ok(), "a fetch may find it");
    assert_eq!(reason(ff("ahead", false)), UP_TO_DATE);
    assert_eq!(reason(ff("current", false)), UP_TO_DATE);
    assert!(ff("current", true).is_ok(), "a fetch may bring commits");
    assert!(reason(ff("missing", true)).contains("no longer exists"));
}

#[test]
fn a_linked_worktree_with_changes_cannot_fast_forward() {
    let mut repo = repo();
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![
        gitcomet_core::domain::WorktreeDirtySummary {
            path: "/tmp/ws/held".into(),
            branch: Some("held".into()),
            modified: 1,
            ..Default::default()
        },
    ]));
    for fetch in [false, true] {
        assert_eq!(
            reason(fast_forward(&repo, "held", fetch)),
            "Commit or stash local changes in /tmp/ws/held first."
        );
    }
}

#[test]
fn a_bare_repository_fast_forwards_its_head_branch() {
    let mut repo = repo();
    repo.worktrees = Loadable::Ready(Arc::new(Vec::new()));
    repo.head_branch = Loadable::Ready("behind".into());
    assert_eq!(reason(fast_forward(&repo, "behind", false)), CURRENT_BRANCH);
    repo.head_commit = Some(id('a'));
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
    assert!(fast_forward(&repo, "behind", false).is_ok());
}

#[test]
fn push_branch_publishes_new_commits_or_sets_an_upstream() {
    let repo = repo();
    let request = push_branch(&repo, "ahead").unwrap();
    assert_eq!(request.expected_remote_tip, Some(id('b')));
    assert_eq!(request.new_tip, id('c'));
    assert!(!request.set_upstream && !request.partial());

    let first = push_branch(&repo, "fresh").unwrap();
    assert_eq!(
        (first.remote.as_str(), first.remote_branch.as_str()),
        ("origin", "fresh")
    );
    assert!(first.set_upstream);
    assert_eq!(first.expected_remote_tip, None);

    assert_eq!(reason(push_branch(&repo, "main")), CURRENT_BRANCH);
    assert_eq!(reason(push_branch(&repo, "behind")), REMOTE_AHEAD);
    assert_eq!(reason(push_branch(&repo, "current")), NOTHING_TO_PUSH);
    assert_eq!(reason(push_branch(&repo, "held")), REMOTE_AHEAD);
    assert!(
        push_branch(&repo, "pending").is_ok(),
        "a pending upstream can be published"
    );

    let mut lonely = repo.clone();
    lonely.remotes = Loadable::Ready(Arc::new(Vec::new()));
    assert!(reason(push_branch(&lonely, "fresh")).contains("Add a remote"));
}

#[test]
fn a_first_push_is_offered_whatever_the_suggested_destination_holds() {
    let mut repo = repo();
    let mut branches = repo.branches.ready().unwrap().as_ref().clone();
    branches[0] = branch("main", 'd', None, 0, 0);
    repo.branches = Loadable::Ready(Arc::new(branches));
    let mut remote_branches = repo.remote_branches.ready().unwrap().as_ref().clone();
    remote_branches.push(RemoteBranch {
        remote: "origin".into(),
        name: "fresh".into(),
        target: id('a'),
    });
    repo.remote_branches = Loadable::Ready(Arc::new(remote_branches));

    let first = push_branch(&repo, "fresh").unwrap();
    assert!(first.set_upstream, "the dialog picks the destination");

    for published in ['a', 'b'] {
        let request = commit_actions(&repo, &Default::default(), &id(published))
            .push
            .unwrap()
            .unwrap();
        assert!(request.set_upstream, "{published}");
    }
}

#[test]
fn push_up_to_here_publishes_only_unpublished_commits_of_the_branch() {
    let repo = repo();
    let request = commit_actions(&repo, &Default::default(), &id('c'))
        .push
        .unwrap()
        .unwrap();
    assert!(request.partial());
    assert_eq!(request.expected_remote_tip, Some(id('b')));
    assert_eq!(request.local_tip, id('d'));
    assert!(
        !commit_actions(&repo, &Default::default(), &id('d'))
            .push
            .unwrap()
            .unwrap()
            .partial()
    );

    assert_eq!(
        reason(
            commit_actions(&repo, &Default::default(), &id('b'))
                .push
                .unwrap()
        ),
        ALREADY_PUBLISHED
    );
    assert_eq!(
        reason(
            commit_actions(&repo, &Default::default(), &id('a'))
                .push
                .unwrap()
        ),
        ALREADY_PUBLISHED
    );
    assert!(
        commit_actions(&repo, &Default::default(), &id('e'))
            .push
            .is_none()
    );
    assert_ne!(
        reason(
            commit_actions(&repo, &Default::default(), &id('b'))
                .push
                .unwrap()
        ),
        BRANCH_CHANGED
    );

    let mut loading = repo.clone();
    loading.history_state.log = Loadable::Loading;
    assert_eq!(
        reason(
            commit_actions(&loading, &Default::default(), &id('c'))
                .push
                .unwrap()
        ),
        REPOSITORY_LOADING_REASON
    );
}

#[test]
fn push_up_to_here_leaves_an_adjusted_branch_to_git_annex() {
    let mut repo = repo();
    repo.head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
    let mut branches = repo.branches.ready().unwrap().as_ref().clone();
    branches[0].name = "adjusted/main(unlocked)".into();
    repo.branches = Loadable::Ready(Arc::new(branches));
    let mut settings = gitcomet_state::model::LargeFileSettings::default();
    assert_eq!(
        reason(commit_actions(&repo, &settings, &id('c')).push.unwrap()),
        "git-annex publishes this adjusted branch. Use Push in the toolbar instead."
    );
    settings.annex_pull_push = false;
    assert!(
        commit_actions(&repo, &settings, &id('c'))
            .push
            .unwrap()
            .is_ok()
    );
}

#[test]
fn deleted_upstreams_do_not_redirect_a_push_to_origin() {
    let mut repo = repo();
    let mut local = branch("fresh", 'd', None, 0, 0);
    let upstream = Upstream {
        remote: "origin".into(),
        branch: "review/pruned".into(),
    };
    local.publication =
        gitcomet_core::domain::BranchPublication::UpstreamGone(upstream.clone().into());
    repo.branches = Loadable::Ready(Arc::new(vec![local]));
    assert_eq!(reason(push_branch(&repo, "fresh")), UPSTREAM_GONE);
    assert_eq!(reason(fast_forward(&repo, "fresh", false)), UPSTREAM_GONE);
    assert_eq!(
        fast_forward(&repo, "fresh", true).unwrap().upstream,
        upstream
    );
}

#[test]
fn push_waits_for_the_named_remote_and_its_destination_snapshot() {
    let mut repo = repo();
    repo.remotes = Loadable::Loading;
    assert_eq!(
        reason(push_branch(&repo, "ahead")),
        REPOSITORY_LOADING_REASON
    );
    assert_eq!(
        reason(
            commit_actions(&repo, &Default::default(), &id('c'))
                .push
                .unwrap()
        ),
        REPOSITORY_LOADING_REASON
    );
    repo.remotes = Loadable::Ready(Arc::new(vec![]));
    assert!(reason(push_branch(&repo, "ahead")).contains("unavailable"));
    assert!(
        reason(
            commit_actions(&repo, &Default::default(), &id('c'))
                .push
                .unwrap()
        )
        .contains("unavailable")
    );
}

#[test]
fn a_wide_merge_leaves_ancestry_to_git_without_enqueuing_all_parents() {
    let result = super::reaches(0, usize::MAX, |node| {
        assert_eq!(node, 0);
        Some(1..super::MENU_WALK_LIMIT + 2)
    });
    assert_eq!(result, None);
}

#[test]
fn a_truncated_history_leaves_membership_to_git() {
    let mut repo = repo();
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![commit('d', Some('e')), commit('c', Some('b'))],
        next_cursor: None,
    }));
    let actions = commit_actions(&repo, &Default::default(), &id('c'));
    assert!(!actions.in_head);
    assert_eq!(actions.push.unwrap().unwrap().new_tip, id('c'));
}

#[test]
fn merge_and_push_follow_second_parents_even_without_a_loaded_page() {
    use gitcomet_core::domain::HistoryMode;
    use gitcomet_core::history_index::HistoryIndex;
    use gitcomet_core::services::{CancellationToken, HistorySnapshot};
    let mut repo = repo();
    repo.history_state.log = Loadable::NotLoaded;
    // d merges a and c. Only the second parent leads to c and then b.
    repo.history_state.indexed.range_index = Some(
        HistoryIndex::from_rows(
            HistorySnapshot("indexed".into()),
            HistoryMode::FullReachable,
            20,
            [0xdd, 0xaa, 0xcc, 0xbb, 0xee]
                .into_iter()
                .flat_map(|b| [b; 20])
                .collect(),
            vec![0, 2, 2, 3, 3, 3],
            vec![1, 2, 3],
            Vec::new(),
            &CancellationToken::default(),
        )
        .unwrap(),
    );
    let actions = commit_actions(&repo, &Default::default(), &id('c'));
    assert!(actions.in_head);
    assert_eq!(actions.push.unwrap().unwrap().new_tip, id('c'));
    assert_eq!(
        reason(
            commit_actions(&repo, &Default::default(), &id('b'))
                .push
                .unwrap()
        ),
        ALREADY_PUBLISHED
    );
    assert_eq!(
        reason(
            commit_actions(&repo, &Default::default(), &id('a'))
                .push
                .unwrap()
        ),
        REMOTE_AHEAD
    );
    assert!(
        commit_actions(&repo, &Default::default(), &id('e'))
            .push
            .is_none()
    );
}
