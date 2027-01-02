use super::*;
use crate::msg::{InternalMsg, WorktreeListRead};
use crate::worktree_ops::{MainDivergence, WorktreeOpsEffect, WorktreeOpsMsg, WorktreeOpsReply};
use gitcomet_core::domain::{UpstreamDivergence, Worktree};
use gitcomet_core::worktree_update::{
    WorktreeUpdate, WorktreeUpdateOutcome, WorktreeUpdatePreview, WorktreeUpdateStrategy,
};

fn send(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    reduce(&mut repos, &id_alloc, state, msg)
}

fn state_with_repo() -> AppState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/main"),
        },
    );
    repo.open = Loadable::Ready(());
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));
    state
}

fn id(n: char) -> CommitId {
    CommitId(n.to_string().repeat(40).into())
}

fn worktree(path: &str, branch: &str, head: char) -> Worktree {
    Worktree {
        path: PathBuf::from(path),
        head: Some(id(head)),
        branch: Some(branch.into()),
        detached: false,
        bare: false,
        missing: false,
        locked: None,
        last_activity: None,
    }
}

fn list(main_head: char, linked_head: char) -> Vec<Worktree> {
    vec![
        worktree("/tmp/main", "main", main_head),
        worktree("/tmp/linked", "feature", linked_head),
    ]
}

fn listed(state: &mut AppState, worktrees: Vec<Worktree>) -> Vec<Effect> {
    send(
        state,
        Msg::Internal(InternalMsg::WorktreesLoaded {
            repo_id: RepoId(1),
            read: WorktreeListRead::explicit(),
            result: Ok(Arc::new(worktrees)),
        }),
    )
}

fn divergence_request(effects: &[Effect]) -> Option<(u64, MainDivergence)> {
    effects.iter().find_map(|effect| match effect {
        Effect::WorktreeOps(WorktreeOpsEffect::LoadMainDivergence { request, key, .. }) => Some((
            *request,
            MainDivergence {
                key: key.clone(),
                counts: vec![(
                    PathBuf::from("/tmp/linked"),
                    UpstreamDivergence {
                        ahead: 1,
                        behind: 2,
                    },
                )],
            },
        )),
        _ => None,
    })
}

fn divergence_loaded(state: &mut AppState, request: u64, counts: MainDivergence) {
    send(
        state,
        Msg::Internal(InternalMsg::WorktreeOps {
            repo_id: RepoId(1),
            reply: WorktreeOpsReply::MainDivergence {
                request,
                result: Ok(counts),
            },
        }),
    );
}

#[test]
fn a_listing_reads_counts_against_the_main_worktree_once_per_set_of_heads() {
    let mut state = state_with_repo();
    let (request, counts) = divergence_request(&listed(&mut state, list('a', 'b'))).unwrap();
    assert_eq!(counts.key.main_head, id('a'));
    assert_eq!(counts.key.linked, [(PathBuf::from("/tmp/linked"), id('b'))]);
    assert!(
        divergence_request(&listed(&mut state, list('a', 'b'))).is_none(),
        "the same heads are already being read"
    );
    divergence_loaded(&mut state, request, counts);
    assert!(divergence_request(&listed(&mut state, list('a', 'b'))).is_none());

    let ops = &state.repos[0].worktree_ops;
    let worktrees = list('a', 'b');
    let shown = ops.main_divergence.as_ref().unwrap();
    assert_eq!(
        shown.for_worktree(&worktrees, &worktrees[1]),
        Some(UpstreamDivergence {
            ahead: 1,
            behind: 2
        })
    );
    let moved = list('c', 'b');
    assert_eq!(
        shown.for_worktree(&moved, &moved[1]),
        None,
        "counts for other heads never show"
    );
    assert!(divergence_request(&listed(&mut state, moved)).is_some());
}

#[test]
fn a_stale_count_reply_is_dropped() {
    let mut state = state_with_repo();
    let (old, old_counts) = divergence_request(&listed(&mut state, list('a', 'b'))).unwrap();
    let (new, new_counts) = divergence_request(&listed(&mut state, list('a', 'c'))).unwrap();
    divergence_loaded(&mut state, old, old_counts);
    assert!(state.repos[0].worktree_ops.main_divergence.is_none());
    divergence_loaded(&mut state, new, new_counts);
    let shown = state.repos[0].worktree_ops.main_divergence.clone().unwrap();
    assert_eq!(shown.key.linked[0].1, id('c'));
}

#[test]
fn bare_main_worktrees_and_lone_worktrees_read_no_counts() {
    let mut state = state_with_repo();
    let mut bare = list('a', 'b');
    bare[0].bare = true;
    assert!(divergence_request(&listed(&mut state, bare)).is_none());
    assert!(divergence_request(&listed(&mut state, list('a', 'b')[..1].to_vec())).is_none());
    let mut missing = list('a', 'b');
    missing[1].missing = true;
    assert!(divergence_request(&listed(&mut state, missing)).is_none());
}

fn preview(path: &str) -> WorktreeUpdatePreview {
    WorktreeUpdatePreview {
        path: PathBuf::from(path),
        head: id('b'),
        branch: Some("feature".into()),
        base: id('a'),
        base_branch: "main".into(),
        ahead: 0,
        behind: 2,
        incoming: Vec::new(),
        dirty_files: 0,
        has_upstream: false,
        blocker: None,
    }
}

fn preview_request(effects: &[Effect]) -> u64 {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::WorktreeOps(WorktreeOpsEffect::Preview { request, .. }) => Some(*request),
            _ => None,
        })
        .expect("a preview load")
}

fn preview_loaded(state: &mut AppState, request: u64, path: &str) {
    send(
        state,
        Msg::Internal(InternalMsg::WorktreeOps {
            repo_id: RepoId(1),
            reply: WorktreeOpsReply::Preview {
                request,
                result: Ok(preview(path)),
            },
        }),
    );
}

fn open_preview(state: &mut AppState, path: &str) -> u64 {
    preview_request(&send(
        state,
        Msg::WorktreeOps(WorktreeOpsMsg::Preview {
            repo_id: RepoId(1),
            path: PathBuf::from(path),
        }),
    ))
}

#[test]
fn a_preview_for_an_earlier_request_is_dropped() {
    let mut state = state_with_repo();
    let first = open_preview(&mut state, "/tmp/a");
    let second = open_preview(&mut state, "/tmp/b");
    preview_loaded(&mut state, first, "/tmp/a");
    let shown = state.repos[0].worktree_ops.preview.as_ref().unwrap();
    assert_eq!(shown.path, PathBuf::from("/tmp/b"));
    assert!(matches!(shown.preview, Loadable::Loading));
    preview_loaded(&mut state, second, "/tmp/b");
    let shown = state.repos[0].worktree_ops.preview.as_ref().unwrap();
    assert!(matches!(&shown.preview, Loadable::Ready(p) if p.path == Path::new("/tmp/b")));

    send(
        &mut state,
        Msg::WorktreeOps(WorktreeOpsMsg::ClosePreview { repo_id: RepoId(1) }),
    );
    preview_loaded(&mut state, second, "/tmp/b");
    assert!(
        state.repos[0].worktree_ops.preview.is_none(),
        "closed stays closed"
    );
}

#[test]
fn commands_run_as_worktree_effects() {
    let mut state = state_with_repo();
    let effects = send(
        &mut state,
        Msg::WorktreeOps(WorktreeOpsMsg::Lock {
            repo_id: RepoId(1),
            path: PathBuf::from("/tmp/linked"),
            reason: Some("on a USB drive".into()),
        }),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::WorktreeOps(WorktreeOpsEffect::Lock { reason: Some(reason), .. })]
            if reason == "on a USB drive"
    ));
    let update = WorktreeUpdate {
        path: PathBuf::from("/tmp/linked"),
        expected_head: id('b'),
        base: id('a'),
        strategy: WorktreeUpdateStrategy::FastForward,
        autostash: false,
    };
    let effects = send(
        &mut state,
        Msg::WorktreeOps(WorktreeOpsMsg::Update {
            repo_id: RepoId(1),
            update,
        }),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::WorktreeOps(WorktreeOpsEffect::Update { .. })]
    ));
}

#[test]
fn a_finished_update_closes_its_preview_and_a_conflict_opens_the_worktree() {
    let mut state = state_with_repo();
    let request = open_preview(&mut state, "/tmp/linked");
    preview_loaded(&mut state, request, "/tmp/linked");
    send(
        &mut state,
        Msg::Internal(InternalMsg::WorktreeOps {
            repo_id: RepoId(1),
            reply: WorktreeOpsReply::Updated {
                path: PathBuf::from("/tmp/linked"),
                outcome: WorktreeUpdateOutcome::FastForwarded,
            },
        }),
    );
    assert!(state.repos[0].worktree_ops.preview.is_none());
    assert_eq!(state.repos.len(), 1);

    let effects = send(
        &mut state,
        Msg::Internal(InternalMsg::WorktreeOps {
            repo_id: RepoId(1),
            reply: WorktreeOpsReply::Updated {
                path: PathBuf::from("/tmp/linked"),
                outcome: WorktreeUpdateOutcome::MergeConflict,
            },
        }),
    );
    assert!(
        state
            .repos
            .iter()
            .any(|repo| repo.spec.workdir == Path::new("/tmp/linked")),
        "the conflicted worktree opens in its own tab"
    );
    assert!(!effects.is_empty());
}
