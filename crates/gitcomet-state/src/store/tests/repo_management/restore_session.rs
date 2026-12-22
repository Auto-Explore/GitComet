use super::*;
use crate::msg::PersistenceEffect;
use crate::store::repository_runtime::RepositoryRuntimes;

#[test]
fn pr530_restore_preserves_repositories_opened_while_waiting_for_git() {
    for external_drop in [false, true] {
        let mut repos = RepositoryRuntimes::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = AppState::test_default();
        let incoming = std::env::temp_dir().join("pr530-incoming");
        let saved = std::env::temp_dir().join("pr530-saved");
        let open = if external_drop {
            Msg::OpenRepoFromExternalDrop(incoming.clone())
        } else {
            Msg::OpenRepo(incoming.clone())
        };
        reduce(&mut repos, &id_alloc, &mut state, open);
        let existing_id = state.active_repo.unwrap();
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::RestoreSession {
                open_repos: vec![saved.clone(), incoming.clone()],
                active_repo: Some(saved.clone()),
            },
        );
        assert_eq!(state.repos.len(), 2);
        let existing = state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == incoming)
            .unwrap();
        assert_eq!(
            existing.id, existing_id,
            "restore replaced a live repository"
        );
        assert_eq!(existing.is_provisional_external_drop_open(), external_drop);
        assert_eq!(
            state.active_repo,
            Some(existing_id),
            "an explicit open keeps focus"
        );
        assert!(state.repos.iter().any(|repo| repo.spec.workdir == saved));
    }
}

#[test]
fn remote_branches_loaded_sets_state() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(RepoId(1));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RemoteBranchesLoaded {
            repo_id: RepoId(1),
            result: Ok(vec![RemoteBranch {
                remote: "origin".to_string(),
                name: "main".to_string(),
                target: CommitId("deadbeef".into()),
            }]),
        }),
    );

    let repo = state.repos.iter().find(|r| r.id == RepoId(1)).unwrap();
    match &repo.remote_branches {
        Loadable::Ready(branches) => {
            assert_eq!(branches.len(), 1);
            assert_eq!(branches[0].remote, "origin");
            assert_eq!(branches[0].name, "main");
        }
        other => panic!("expected Ready remote_branches, got {other:?}"),
    }
}

#[test]
fn restore_session_opens_only_active_repo_and_selects_active_repo() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let _ = std::fs::create_dir_all(&repo_a);
    let _ = std::fs::create_dir_all(&repo_b);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_a.clone(), repo_b],
            active_repo: Some(repo_a.clone()),
        },
    );

    assert_eq!(state.repos.len(), 2);
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::OpenRepo { .. }))
            .count(),
        1
    );
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(
                e,
                Effect::Persistence(PersistenceEffect::PersistSession { .. })
            ))
            .count(),
        1
    );

    let active_repo_id = state.active_repo.expect("active repo is set");
    let active_workdir = state
        .repos
        .iter()
        .find(|r| r.id == active_repo_id)
        .expect("active repo exists")
        .spec
        .workdir
        .clone();

    assert_eq!(active_workdir, super::reducer::normalize_repo_path(repo_a));
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == active_repo_id)
            .expect("active repo exists")
            .open,
        Loadable::Loading
    ));
    assert!(
        state
            .repos
            .iter()
            .filter(|repo| repo.id != active_repo_id)
            .all(|repo| matches!(repo.open, Loadable::NotLoaded))
    );
}

fn tab_reads(effects: &[Effect]) -> Option<Vec<crate::msg::RepoTabRead>> {
    let mut batches = effects.iter().filter_map(|effect| match effect {
        Effect::ReadRepoTabs(batch) => Some(batch.clone()),
        _ => None,
    });
    let batch = batches.next();
    assert!(batches.next().is_none(), "one batch is out at a time");
    batch
}

fn workdirs(batch: &[crate::msg::RepoTabRead]) -> Vec<PathBuf> {
    batch.iter().map(|read| read.workdir.clone()).collect()
}

fn tracked(
    batch: Vec<crate::msg::RepoTabRead>,
    tracking: impl Fn(&Path) -> Result<gitcomet_core::domain::HeadTracking>,
) -> Msg {
    use gitcomet_core::services::{RepositoryLocation, RepositoryTabSnapshot};
    Msg::Internal(crate::msg::InternalMsg::RepoTabsTracked(
        batch
            .into_iter()
            .map(|read| crate::msg::RepoTabTracking {
                snapshot: tracking(&read.workdir).map(|tracking| RepositoryTabSnapshot {
                    location: RepositoryLocation {
                        common_dir: Some(read.workdir.join(".git")),
                        linked: false,
                    },
                    tracking,
                }),
                read,
            })
            .collect(),
    ))
}

fn restore_tabs(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    count: usize,
) -> (tempfile::TempDir, Vec<PathBuf>, Vec<Effect>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths: Vec<_> = (0..count)
        .map(|index| dir.path().join(format!("repo-{index:02}")))
        .collect();
    let effects = reduce(
        repos,
        id_alloc,
        state,
        Msg::RestoreSession {
            open_repos: paths.clone(),
            active_repo: Some(paths[0].clone()),
        },
    );
    (dir, paths, effects)
}

fn behind(count: usize) -> gitcomet_core::domain::HeadTracking {
    gitcomet_core::domain::HeadTracking::Tracking {
        branch: "main".into(),
        upstream: gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        divergence: Some(gitcomet_core::domain::UpstreamDivergence {
            ahead: 0,
            behind: count,
        }),
    }
}

#[test]
fn restore_session_reads_every_unselected_tab_without_opening_it() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 3);

    let batch = tab_reads(&effects).expect("the unselected tabs are read");
    assert_eq!(workdirs(&batch), paths[1..]);
    assert!(
        state.repos[1..]
            .iter()
            .all(|repo| matches!(repo.open, Loadable::NotLoaded))
    );
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::References(crate::msg::ReferenceEffect::LoadUpstreamDivergence { .. })
    )));
    assert!(
        state.repos[1..]
            .iter()
            .all(RepoState::awaiting_tab_location)
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |path| {
            if path == paths[1] {
                Ok(behind(1))
            } else {
                Err(Error::new(ErrorKind::Unsupported("tracking")))
            }
        }),
    );
    assert!(state.repos[1].has_tracked_tab_location());
    assert!(!state.repos[2].awaiting_tab_location());
    assert!(!state.repos[2].has_tracked_tab_location());
}

#[test]
fn the_sweep_reads_one_batch_at_a_time_and_finishes_a_pass_before_repeating_it() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 41);
    let recheck = || Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck);
    let detached = |_: &Path| Ok(gitcomet_core::domain::HeadTracking::Detached);

    let first = tab_reads(&effects).expect("first batch");
    assert_eq!(workdirs(&first), paths[1..17]);
    for _ in 0..2 {
        let while_reading = reduce(&mut repos, &id_alloc, &mut state, recheck());
        assert_eq!(tab_reads(&while_reading), None);
    }

    let effects = reduce(&mut repos, &id_alloc, &mut state, tracked(first, detached));
    let second = tab_reads(&effects).expect("second batch");
    assert_eq!(workdirs(&second), paths[17..33]);
    let effects = reduce(&mut repos, &id_alloc, &mut state, tracked(second, detached));
    let rest = tab_reads(&effects).expect("the rest of the first pass");
    assert_eq!(workdirs(&rest), paths[33..]);

    let effects = reduce(&mut repos, &id_alloc, &mut state, tracked(rest, detached));
    let again = tab_reads(&effects).expect("the rechecks asked for one more pass");
    assert_eq!(workdirs(&again), paths[1..17]);
    let effects = reduce(&mut repos, &id_alloc, &mut state, tracked(again, detached));
    assert_eq!(
        tab_reads(&effects),
        None,
        "only the first batch predates the rechecks"
    );
    let effects = reduce(&mut repos, &id_alloc, &mut state, recheck());
    assert_eq!(
        tab_reads(&effects).map(|batch| workdirs(&batch)),
        Some(paths[1..17].to_vec())
    );
}

#[test]
fn a_read_marks_the_tab_and_a_missing_folder_warns_until_a_read_finds_it_again() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 3);
    let gone = paths[2].clone();
    let batch = tab_reads(&effects).expect("batch");

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |workdir| {
            if workdir == gone {
                Err(Error::from(std::io::Error::from(
                    std::io::ErrorKind::NotFound,
                )))
            } else {
                Ok(behind(3))
            }
        }),
    );
    assert_eq!(tab_reads(&effects), None);
    assert!(matches!(
        &state.repos[1].tracking,
        crate::model::RepoTrackingState::Current(snapshot) if snapshot.tracking == behind(3)
    ));
    assert!(!state.repos[1].feedback.missing_on_disk);
    assert!(state.repos[2].feedback.missing_on_disk);
    assert!(matches!(
        state.repos[2].auto_fetch.status,
        crate::model::AutoFetchStatus::Idle
    ));
    assert!(state.repos[2].feedback.diagnostics.is_empty());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let batch = tab_reads(&effects).expect("recheck");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(3))),
    );
    assert!(!state.repos[2].feedback.missing_on_disk);
}

#[test]
fn large_unchanged_sweeps_bound_publications_and_preserve_revisions() {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, _paths, initial) = restore_tabs(&mut repos, &id_alloc, &mut state, 1_000);
    let finish =
        |repos: &mut RepositoryRuntimes, state: &mut AppState, mut effects: Vec<Effect>| {
            let mut reads = 0;
            let mut replies = 0;
            while let Some(batch) = tab_reads(&effects) {
                reads += batch.len();
                replies += 1;
                effects = reduce(repos, &id_alloc, state, tracked(batch, |_| Ok(behind(2))));
            }
            assert_eq!(reads, 999);
            replies
        };
    finish(&mut repos, &mut state, initial);
    let revisions = |state: &AppState| {
        state
            .repos
            .iter()
            .map(|repo| repo.upstream_divergence_rev)
            .collect::<Vec<_>>()
    };
    let before = revisions(&state);
    let recheck = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let replies = finish(&mut repos, &mut state, recheck);
    assert!(
        replies <= 16,
        "{replies} store publications for an unchanged sweep"
    );
    assert_eq!(revisions(&state), before);
}

#[test]
fn a_read_that_fails_greys_the_mark_without_reporting_a_failed_fetch() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, _paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 2);
    let batch = tab_reads(&effects).expect("batch");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(3))),
    );
    let recheck = |state: &mut AppState, repos: &mut RepositoryRuntimes| {
        let effects = reduce(
            repos,
            &id_alloc,
            state,
            Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
        );
        tab_reads(&effects).expect("recheck")
    };

    let batch = recheck(&mut state, &mut repos);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| {
            Err(Error::new(ErrorKind::Backend(
                "disk briefly unreadable".into(),
            )))
        }),
    );
    let repo = &state.repos[1];
    assert!(repo.tracking_is_stale());
    assert!(!repo.feedback.missing_on_disk);
    assert!(matches!(
        repo.auto_fetch.status,
        crate::model::AutoFetchStatus::Idle
    ));

    let batch = recheck(&mut state, &mut repos);
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(3))),
    );
    assert!(!state.repos[1].tracking_is_stale());
    assert!(
        !state.repos[1].needs_auto_fetch_refresh(),
        "the read that succeeded leaves nothing for the next fetch to retry"
    );
}

#[test]
fn a_tab_read_started_before_a_fetch_cannot_replace_the_stale_snapshot() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, _paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 3);
    let initial = tab_reads(&effects).unwrap();
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(initial, |_| Ok(behind(2))),
    );
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let before_fetch = tab_reads(&effects).unwrap();
    let repo_id = state.repos[1].id;
    let lifetime = state.repos[1].lifetime_id();
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::AutoFetchRefresh { repo_id, lifetime }),
    );
    assert!(tab_reads(&effects).is_none());
    assert!(state.repos[1].tracking_is_stale());
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(before_fetch, |_| Ok(behind(0))),
    );
    let replacement = tab_reads(&effects).unwrap();
    assert_eq!(replacement.len(), 1);
    assert_eq!(replacement[0].lifetime, lifetime);
    assert!(matches!(
        &state.repos[1].tracking,
        crate::model::RepoTrackingState::Stale(snapshot) if snapshot.tracking == behind(2)
    ));
    assert!(matches!(
        &state.repos[2].tracking,
        crate::model::RepoTrackingState::Current(snapshot) if snapshot.tracking == behind(0)
    ));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(replacement, |_| Ok(behind(4))),
    );
    assert!(matches!(
        &state.repos[1].tracking,
        crate::model::RepoTrackingState::Current(snapshot) if snapshot.tracking == behind(4)
    ));
}

#[test]
fn a_read_answered_after_its_tab_was_selected_or_reloaded_is_dropped() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, _paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 3);
    let batch = tab_reads(&effects).expect("batch");
    let selected = state.repos[1].id;
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: selected },
    );
    state.repos[2].set_upstream_divergence(Loadable::Ready(None));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(3))),
    );
    for repo in &state.repos[1..] {
        assert!(matches!(
            repo.tracking,
            crate::model::RepoTrackingState::Unknown
        ));
    }
}

#[test]
fn a_selected_tab_whose_open_failed_is_read_by_the_sweep_and_opens_once_its_folder_is_back() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 2);
    let batch = tab_reads(&effects).expect("batch");
    assert_eq!(workdirs(&batch), paths[1..], "an opening tab reads its own");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    let selected = state.active_repo.expect("selected tab");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: selected,
            spec: RepoSpec {
                workdir: paths[0].clone(),
            },
            error: Error::from(std::io::Error::from(std::io::ErrorKind::NotFound)),
        }),
    );
    assert!(state.repos[0].feedback.missing_on_disk);
    assert!(matches!(state.repos[0].open, Loadable::Error(_)));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let batch = tab_reads(&effects).expect("recheck");
    assert_eq!(workdirs(&batch), paths);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    assert!(!state.repos[0].feedback.missing_on_disk);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::OpenRepo { repo_id, .. } if *repo_id == selected
        )),
        "{effects:?}"
    );
    assert!(matches!(state.repos[0].open, Loadable::Loading));
}

#[test]
fn a_selected_tab_whose_open_failed_with_its_folder_in_place_is_not_reopened_by_a_read() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 2);
    let batch = tab_reads(&effects).expect("batch");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    let selected = state.active_repo.expect("selected tab");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoOpenedErr {
            repo_id: selected,
            spec: RepoSpec {
                workdir: paths[0].clone(),
            },
            error: Error::new(ErrorKind::Backend("unreadable configuration".into())),
        }),
    );
    assert!(!state.repos[0].feedback.missing_on_disk);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let batch = tab_reads(&effects).expect("recheck");
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. })),
        "{effects:?}"
    );
    assert!(matches!(state.repos[0].open, Loadable::Error(_)));
}

#[test]
fn a_tab_left_while_it_was_still_opening_is_read_by_the_sweep() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 3);
    let batch = tab_reads(&effects).expect("batch");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    assert!(matches!(state.repos[0].open, Loadable::Loading));

    let second = state.repos[1].id;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: second },
    );
    assert!(matches!(state.repos[0].open, Loadable::NotLoaded));
    assert_eq!(
        tab_reads(&effects).map(|batch| workdirs(&batch)),
        Some(vec![paths[0].clone()]),
        "nothing else would read the tab whose open the switch cancelled"
    );
}

#[test]
fn a_tab_left_while_its_tracking_read_was_running_is_read_by_the_sweep() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 2);
    let batch = tab_reads(&effects).expect("batch");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    let first = &mut state.repos[0];
    first.set_open(Loadable::Ready(()));
    first.tracking = crate::model::RepoTrackingState::Current(crate::model::RepoTrackingSnapshot {
        tracking: behind(2),
        checked_at: SystemTime::UNIX_EPOCH,
    });
    assert!(
        first
            .loads_in_flight
            .request(crate::model::LoadKind::UpstreamDivergence)
    );

    let second = state.repos[1].id;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: second },
    );
    assert!(state.repos[0].tracking_is_stale());
    assert_eq!(
        tab_reads(&effects).map(|batch| workdirs(&batch)),
        Some(vec![paths[0].clone()])
    );
}

#[test]
fn a_tab_left_with_current_tracking_is_not_read_again() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let (_dir, _paths, effects) = restore_tabs(&mut repos, &id_alloc, &mut state, 2);
    let batch = tab_reads(&effects).expect("batch");
    let first = &mut state.repos[0];
    first.set_open(Loadable::Ready(()));
    first.tracking = crate::model::RepoTrackingState::Current(crate::model::RepoTrackingSnapshot {
        tracking: behind(2),
        checked_at: SystemTime::UNIX_EPOCH,
    });

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RepoTabs(crate::msg::RepoTabsMsg::Recheck),
    );
    let second = state.repos[1].id;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: second },
    );
    assert_eq!(tab_reads(&effects), None);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        tracked(batch, |_| Ok(behind(0))),
    );
    assert_eq!(tab_reads(&effects), None);
}

#[test]
fn selecting_inactive_restored_repo_cancels_previous_load_and_starts_open() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_a, repo_b],
            active_repo: None,
        },
    );

    let previous_active = state.active_repo.expect("active repo exists");
    let previous_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == previous_active)
        .expect("previous active repo exists")
        .load_epoch;
    let inactive_repo = state
        .repos
        .iter()
        .find(|repo| repo.id != previous_active)
        .expect("inactive repo exists")
        .id;
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == inactive_repo)
            .expect("inactive repo exists")
            .open,
        Loadable::NotLoaded
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo {
            repo_id: inactive_repo,
        },
    );

    assert_eq!(state.active_repo, Some(inactive_repo));
    assert!(has_cancel_repo_loads_effect(
        &effects,
        previous_active,
        previous_epoch
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == inactive_repo
    )));
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == inactive_repo)
            .expect("inactive repo exists")
            .open,
        Loadable::Loading
    ));
}

#[test]
fn selecting_third_restored_repo_while_second_is_opening_cancels_second_open() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    let repo_c = dir.path().join("repo-c");
    std::fs::create_dir_all(&repo_a).expect("create repo-a");
    std::fs::create_dir_all(&repo_b).expect("create repo-b");
    std::fs::create_dir_all(&repo_c).expect("create repo-c");

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_a.clone(), repo_b, repo_c],
            active_repo: Some(repo_a),
        },
    );

    let repo1 = RepoId(1);
    let repo2 = RepoId(2);
    let repo3 = RepoId(3);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo2 },
    );
    assert_eq!(state.active_repo, Some(repo2));
    assert!(has_cancel_repo_loads_effect(
        &effects,
        repo1,
        crate::model::RepoLoadEpoch::default()
    ));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == repo2
    )));

    let repo2_epoch = state
        .repos
        .iter()
        .find(|repo| repo.id == repo2)
        .expect("repo2 exists")
        .load_epoch;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: repo3 },
    );

    assert_eq!(state.active_repo, Some(repo3));
    assert!(has_cancel_repo_loads_effect(&effects, repo2, repo2_epoch));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, .. } if *repo_id == repo3
    )));
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo2)
            .expect("repo2 exists")
            .open,
        Loadable::NotLoaded
    ));
    assert!(matches!(
        state
            .repos
            .iter()
            .find(|repo| repo.id == repo3)
            .expect("repo3 exists")
            .open,
        Loadable::Loading
    ));
}

#[test]
fn restore_session_resolves_history_mode_precedence_per_repository() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let dir = tempfile::tempdir().expect("tempdir");
    let session_file = dir.path().join("session.json");
    let repo_mode = dir.path().join("repo-mode");
    let repo_legacy = dir.path().join("repo-legacy");
    let repo_default = dir.path().join("repo-default");
    std::fs::create_dir_all(&repo_mode).expect("create repo-mode");
    std::fs::create_dir_all(&repo_legacy).expect("create repo-legacy");
    std::fs::create_dir_all(&repo_default).expect("create repo-default");
    let normalized_repo_mode = super::reducer::normalize_repo_path(repo_mode.clone());
    let normalized_repo_legacy = super::reducer::normalize_repo_path(repo_legacy.clone());
    let normalized_repo_default = super::reducer::normalize_repo_path(repo_default.clone());

    crate::session::persist_ui_settings_to_path(
        crate::session::UiSettings {
            default_history_mode: Some(LogScope::MergesOnly),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist default history mode");
    crate::session::persist_repo_history_mode_to_path(
        &normalized_repo_mode,
        LogScope::NoMerges,
        &session_file,
    )
    .expect("persist repo mode");
    crate::session::persist_repo_history_scope_to_path(
        &normalized_repo_legacy,
        LogScope::CurrentBranch,
        &session_file,
    )
    .expect("persist legacy scope");

    let _session_file_override =
        crate::session::push_test_session_file_path_override(Some(session_file.clone()));
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RestoreSession {
            open_repos: vec![repo_mode.clone(), repo_legacy.clone(), repo_default.clone()],
            active_repo: Some(repo_default.clone()),
        },
    );

    let by_workdir = state
        .repos
        .iter()
        .map(|repo| (repo.spec.workdir.clone(), repo.history_state.history_scope))
        .collect::<FxHashMap<_, _>>();

    assert_eq!(
        by_workdir.get(&normalized_repo_mode),
        Some(&LogScope::NoMerges)
    );
    assert_eq!(
        by_workdir.get(&normalized_repo_legacy),
        Some(&LogScope::FirstParent)
    );
    assert_eq!(
        by_workdir.get(&normalized_repo_default),
        Some(&LogScope::MergesOnly)
    );
    assert_eq!(
        state.active_repo.and_then(|repo_id| state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| repo.spec.workdir.clone())),
        Some(normalized_repo_default.clone())
    );
    let updates = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persistence(PersistenceEffect::PersistRepoHistoryModesBatch {
                updates,
                ..
            }) => Some(updates),
            _ => None,
        })
        .expect("expected async history mode batch persist effect");
    assert!(updates.contains(&(normalized_repo_legacy.clone(), LogScope::FirstParent)));
    assert!(updates.contains(&(normalized_repo_default.clone(), LogScope::MergesOnly)));
    crate::session::persist_repo_history_modes_batch_to_path(updates, &session_file)
        .expect("apply async history mode batch persist effect");
    assert_eq!(
        crate::session::load_repo_history_mode_from_path(&normalized_repo_mode, &session_file),
        Some(LogScope::NoMerges)
    );
    assert_eq!(
        crate::session::load_repo_history_mode_from_path(&normalized_repo_legacy, &session_file),
        Some(LogScope::FirstParent)
    );
    assert_eq!(
        crate::session::load_repo_history_mode_from_path(&normalized_repo_default, &session_file),
        Some(LogScope::MergesOnly)
    );
}
