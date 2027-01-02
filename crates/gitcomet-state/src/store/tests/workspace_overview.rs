use super::*;
use crate::model::{AppNotificationKind, RepoTrackingSnapshot, RepoTrackingState};
use crate::msg::{InternalMsg, RepoCommandEffect};
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::workspace_overview::{
    BatchTotals, OverviewReadout, OverviewSort, RowState, WorkspaceOverviewEffect,
    WorkspaceOverviewMsg, WorkspaceOverviewReply, rows, sync_badge,
};
use gitcomet_core::domain::{HeadTracking, Upstream, UpstreamDivergence};
use std::sync::atomic::AtomicU64;

const ZERO: &str = "0000000000000000000000000000000000000000";
const A: &str = "7d8460f84630936355c74b54649b447c2fefbbd7";

struct Harness {
    repos: RepositoryRuntimes,
    id_alloc: AtomicU64,
    state: AppState,
}

impl Harness {
    fn new() -> Self {
        Self {
            repos: RepositoryRuntimes::default(),
            id_alloc: AtomicU64::new(100),
            state: AppState::test_default(),
        }
    }

    /// A tab whose repository is open and live.
    fn live(&mut self, id: u64) -> RepoId {
        let repo_id = self.tab(id);
        let path = format!("/tmp/repo{id}");
        self.repos
            .attach_repository_for_test(repo_id, Arc::new(DummyRepo::new(path.as_str())));
        self.repo(repo_id).open = Loadable::Ready(());
        repo_id
    }

    /// A restored tab that was never opened.
    fn tab(&mut self, id: u64) -> RepoId {
        let repo_id = RepoId(id);
        self.state.repos.push(RepoState::new_opening(
            repo_id,
            RepoSpec {
                workdir: PathBuf::from(format!("/tmp/repo{id}")),
            },
        ));
        self.state.repos.last_mut().unwrap().open = Loadable::NotLoaded;
        repo_id
    }

    fn repo(&mut self, repo_id: RepoId) -> &mut RepoState {
        self.state
            .repos
            .iter_mut()
            .find(|repo| repo.id == repo_id)
            .unwrap()
    }

    fn send(&mut self, msg: Msg) -> Vec<Effect> {
        reduce(&mut self.repos, &self.id_alloc, &mut self.state, msg)
    }

    fn overview(&mut self, msg: WorkspaceOverviewMsg) -> Vec<Effect> {
        self.send(Msg::WorkspaceOverview(msg))
    }

    fn reply(&mut self, reply: WorkspaceOverviewReply) -> Vec<Effect> {
        self.send(Msg::Internal(InternalMsg::WorkspaceOverview(reply)))
    }

    fn live_fetch_finished(&mut self, repo_id: RepoId, stdout: &str) -> Vec<Effect> {
        let mut output = CommandOutput::empty_success("git fetch");
        output.stdout = stdout.to_owned();
        self.send(Msg::Internal(InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::FetchAll,
            result: Ok(output),
        }))
    }

    fn generation(&self) -> u64 {
        self.state
            .workspace_overview
            .fetch
            .as_ref()
            .unwrap()
            .generation
    }
}

fn live_fetches(effects: &[Effect]) -> Vec<RepoId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::RepoCommand(RepoCommandEffect::FetchAll { repo_id, .. }) => Some(*repo_id),
            _ => None,
        })
        .collect()
}

fn handle_fetches(effects: &[Effect]) -> Vec<RepoId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::WorkspaceOverview(WorkspaceOverviewEffect::Fetch { repo_id, .. }) => {
                Some(*repo_id)
            }
            _ => None,
        })
        .collect()
}

fn reads(effects: &[Effect]) -> Vec<(RepoId, u64)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::WorkspaceOverview(WorkspaceOverviewEffect::Read {
                repo_id, request, ..
            }) => Some((*repo_id, *request)),
            _ => None,
        })
        .collect()
}

fn readout(tracking: HeadTracking, common_dir: &str) -> OverviewReadout {
    OverviewReadout {
        tracking,
        unborn: false,
        bare: false,
        dirty_files: 0,
        common_dir: PathBuf::from(common_dir),
    }
}

fn tracking(behind: usize, ahead: usize) -> HeadTracking {
    HeadTracking::Tracking {
        branch: "main".into(),
        upstream: Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        },
        divergence: Some(UpstreamDivergence { ahead, behind }),
    }
}

#[test]
fn a_batch_runs_two_at_a_time_and_fetches_a_shared_git_directory_once() {
    let mut harness = Harness::new();
    let first = harness.live(1);
    let second = harness.live(2);
    let worktree = harness.live(3);
    let fourth = harness.live(4);
    let shared: Arc<Path> = Arc::from(Path::new("/tmp/repo1/.git"));
    harness.repo(first).common_dir = Some(Arc::clone(&shared));
    harness.repo(worktree).common_dir = Some(shared);

    let effects = harness.overview(WorkspaceOverviewMsg::FetchAll);
    assert_eq!(live_fetches(&effects), vec![first, second]);
    let fetch = harness.state.workspace_overview.fetch.as_ref().unwrap();
    assert_eq!(
        fetch.totals.total, 3,
        "the linked worktree shares repo1's fetch"
    );

    let effects =
        harness.live_fetch_finished(first, &format!("* {ZERO} {A} refs/remotes/origin/new\n"));
    assert_eq!(live_fetches(&effects), vec![fourth]);
    let summary = harness.repo(first).last_fetch.clone().unwrap();
    assert_eq!(
        summary.outcome,
        crate::workspace_overview::FetchOutcome::Fetched(
            gitcomet_core::fetch_summary::FetchSummary {
                new_branches: 1,
                ..Default::default()
            }
        )
    );

    harness.live_fetch_finished(second, "");
    harness.live_fetch_finished(fourth, "");
    assert!(harness.state.workspace_overview.fetch.is_none());
    assert_eq!(
        harness.state.workspace_overview.last_batch,
        Some(BatchTotals {
            total: 3,
            fetched: 3,
            updated: 1,
            failed: 0,
            skipped: 0,
        })
    );
    let notification = harness.state.notifications.last().unwrap();
    assert_eq!(notification.message, "Fetch all: 3 fetched · 1 updated");
}

#[test]
fn cancel_skips_the_rest_and_a_failure_does_not_stop_the_batch() {
    let mut harness = Harness::new();
    let ids: Vec<_> = (1..=4).map(|id| harness.tab(id)).collect();

    let effects = harness.overview(WorkspaceOverviewMsg::FetchAll);
    assert_eq!(handle_fetches(&effects), vec![ids[0], ids[1]]);
    let generation = harness.generation();

    let effects = harness.reply(WorkspaceOverviewReply::Fetched {
        repo_id: ids[0],
        generation,
        result: Err(Error::new(ErrorKind::Backend(
            "could not resolve host".into(),
        ))),
    });
    assert_eq!(
        handle_fetches(&effects),
        vec![ids[2]],
        "the failure frees a slot"
    );
    assert!(harness.repo(ids[0]).last_fetch.as_ref().unwrap().failed());

    harness.overview(WorkspaceOverviewMsg::CancelFetch);
    let effects = harness.overview(WorkspaceOverviewMsg::FetchAll);
    assert!(
        effects.is_empty(),
        "a second batch waits for the cancel to finish"
    );
    assert_eq!(
        harness.state.notifications.last().unwrap().kind,
        AppNotificationKind::Warning
    );

    for repo_id in [ids[1], ids[2]] {
        let effects = harness.reply(WorkspaceOverviewReply::Fetched {
            repo_id,
            generation,
            result: Ok(CommandOutput::empty_success("git fetch")),
        });
        assert!(
            handle_fetches(&effects).is_empty(),
            "nothing starts after a cancel"
        );
    }
    assert_eq!(
        harness.state.workspace_overview.last_batch,
        Some(BatchTotals {
            total: 4,
            fetched: 2,
            updated: 0,
            failed: 1,
            skipped: 1,
        })
    );
}

#[test]
fn a_stale_fetch_or_read_is_dropped() {
    let mut harness = Harness::new();
    let repo_id = harness.tab(1);
    let other = harness.tab(2);
    harness.overview(WorkspaceOverviewMsg::Fetch { repo_id });
    let generation = harness.generation();

    harness.reply(WorkspaceOverviewReply::Fetched {
        repo_id,
        generation: generation.wrapping_add(7),
        result: Ok(CommandOutput::empty_success("git fetch")),
    });
    let fetch = harness.state.workspace_overview.fetch.as_ref().unwrap();
    assert!(
        fetch.is_fetching(repo_id),
        "a reply from another batch is not this batch's"
    );

    let effects = harness.overview(WorkspaceOverviewMsg::Open);
    let (read_id, request) = reads(&effects)
        .into_iter()
        .find(|(id, _)| *id == other)
        .unwrap();
    harness.reply(WorkspaceOverviewReply::Read {
        repo_id: read_id,
        request: request.wrapping_add(1),
        result: Ok(readout(tracking(3, 0), "/tmp/repo2/.git")),
    });
    assert!(harness.state.workspace_overview.readout(other).is_none());
    harness.reply(WorkspaceOverviewReply::Read {
        repo_id: read_id,
        request,
        result: Ok(readout(tracking(3, 0), "/tmp/repo2/.git")),
    });
    assert!(harness.state.workspace_overview.readout(other).is_some());
}

#[test]
fn opening_reads_parked_and_unopened_tabs_two_at_a_time_without_loading_them() {
    let mut harness = Harness::new();
    let live = harness.live(1);
    let parked = harness.live(2);
    harness.repo(parked).set_backend_parked_for_test(true);
    let unopened = [harness.tab(3), harness.tab(4)];

    let effects = harness.overview(WorkspaceOverviewMsg::Open);
    assert_eq!(
        reads(&effects)
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![parked, unopened[0]]
    );
    for effect in &effects {
        assert!(
            matches!(
                effect,
                Effect::WorkspaceOverview(WorkspaceOverviewEffect::Read { .. })
                    | Effect::References(crate::msg::ReferenceEffect::LoadUpstreamDivergence {
                        repo_id: _
                    })
            ),
            "only tracking reads: {effect:?}"
        );
    }
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::References(crate::msg::ReferenceEffect::LoadUpstreamDivergence { repo_id })
            if *repo_id == live
    )));

    let (_, request) = reads(&effects)[0];
    let effects = harness.reply(WorkspaceOverviewReply::Read {
        repo_id: parked,
        request,
        result: Ok(readout(tracking(0, 2), "/tmp/repo2/.git")),
    });
    assert_eq!(
        reads(&effects)
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![unopened[1]]
    );
}

#[test]
fn rows_show_a_plain_state_where_counts_do_not_apply() {
    let mut harness = Harness::new();
    let ids: Vec<_> = (1..=6).map(|id| harness.tab(id)).collect();
    let overview = &mut harness.state.workspace_overview;
    overview.set_readout_for_test(ids[0], Ok(readout(tracking(3, 1), "/a")));
    overview.set_readout_for_test(ids[1], Ok(readout(HeadTracking::Detached, "/b")));
    overview.set_readout_for_test(
        ids[2],
        Ok(readout(
            HeadTracking::Untracked {
                branch: "topic".into(),
            },
            "/c",
        )),
    );
    overview.set_readout_for_test(ids[3], Err("No such file or directory".into()));
    let mut unborn = readout(
        HeadTracking::Untracked {
            branch: "main".into(),
        },
        "/e",
    );
    unborn.unborn = true;
    unborn.dirty_files = 2;
    overview.set_readout_for_test(ids[4], Ok(unborn));
    harness.repo(ids[5]).tracking = RepoTrackingState::Stale(RepoTrackingSnapshot {
        tracking: tracking(0, 4),
        checked_at: SystemTime::UNIX_EPOCH,
    });
    harness.repo(ids[5]).last_fetch = Some(crate::workspace_overview::LastFetch {
        at: SystemTime::UNIX_EPOCH,
        outcome: crate::workspace_overview::FetchOutcome::Failed("auth failed".into()),
    });

    let listed = rows(&harness.state, OverviewSort::TabOrder);
    let states: Vec<_> = listed.iter().map(|row| row.state.clone()).collect();
    assert_eq!(
        states,
        vec![
            RowState::Tracking,
            RowState::Detached,
            RowState::NoUpstream,
            RowState::CannotRead("No such file or directory".into()),
            RowState::NoCommits,
            RowState::FetchFailed("auth failed".into()),
        ]
    );
    assert_eq!((listed[0].behind(), listed[0].ahead()), (3, 1));
    assert_eq!(listed[2].branch.as_deref(), Some("topic"));

    let sorted: Vec<_> = rows(&harness.state, OverviewSort::NeedsAttention)
        .into_iter()
        .map(|row| row.repo_id)
        .collect();
    assert_eq!(
        sorted,
        vec![ids[3], ids[5], ids[0], ids[4], ids[1], ids[2]],
        "failed, behind, ahead, modified, then tab order"
    );
}

#[test]
fn a_tab_and_its_row_show_the_newest_counts() {
    let mut harness = Harness::new();
    let ids = [harness.tab(1), harness.tab(2)];
    let effects = harness.overview(WorkspaceOverviewMsg::Open);
    // The second tab learns newer counts while the overview still reads it.
    harness.repo(ids[1]).tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
        tracking: tracking(0, 1),
        checked_at: SystemTime::UNIX_EPOCH,
    });
    harness
        .repo(ids[1])
        .set_upstream_divergence(Loadable::Ready(tracking(0, 1).divergence()));
    for (repo_id, request) in reads(&effects) {
        harness.reply(WorkspaceOverviewReply::Read {
            repo_id,
            request,
            result: Ok(readout(tracking(3, 0), "/tmp/.git")),
        });
    }

    let counts = |harness: &Harness| {
        rows(&harness.state, OverviewSort::TabOrder)
            .iter()
            .map(|row| (row.behind(), row.ahead()))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&harness), vec![(3, 0), (0, 1)]);
    assert_eq!(
        harness.repo(ids[0]).upstream_divergence,
        Loadable::Ready(tracking(3, 0).divergence()),
        "the tab's own marks follow the overview's read"
    );
    assert_eq!(sync_badge(&harness.state).to_sync, 2);

    // A later check of the tab replaces what the overview read.
    harness.repo(ids[0]).tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
        tracking: tracking(0, 0),
        checked_at: SystemTime::UNIX_EPOCH,
    });
    assert_eq!(counts(&harness), vec![(0, 0), (0, 1)]);
    assert_eq!(sync_badge(&harness.state).to_sync, 1);
}

#[test]
fn closing_a_tab_in_the_batch_counts_it_skipped() {
    let mut harness = Harness::new();
    let first = harness.tab(1);
    harness.tab(2);
    harness.overview(WorkspaceOverviewMsg::FetchAll);
    harness.send(Msg::CloseRepo { repo_id: first });
    let generation = harness.generation();
    harness.reply(WorkspaceOverviewReply::Fetched {
        repo_id: RepoId(2),
        generation,
        result: Ok(CommandOutput::empty_success("git fetch")),
    });
    assert_eq!(
        harness.state.workspace_overview.last_batch,
        Some(BatchTotals {
            total: 2,
            fetched: 1,
            updated: 0,
            failed: 0,
            skipped: 1,
        })
    );
}

#[test]
fn closing_running_tabs_goes_on_with_the_next_one() {
    type Close = fn(&mut Harness, [RepoId; 2]) -> Vec<Effect>;
    let close_one_by_one = |harness: &mut Harness, ids: [RepoId; 2]| {
        let mut effects = harness.send(Msg::CloseRepo { repo_id: ids[0] });
        effects.extend(harness.send(Msg::CloseRepo { repo_id: ids[1] }));
        effects
    };
    let close_together = |harness: &mut Harness, ids: [RepoId; 2]| {
        harness.send(Msg::CloseRepos {
            repo_ids: ids.to_vec(),
            activate_after: None,
        })
    };
    let closers: [Close; 2] = [close_one_by_one, close_together];
    for close in closers {
        let mut harness = Harness::new();
        let [first, second, third] = [1, 2, 3].map(|id| harness.tab(id));
        let open_reads = harness.overview(WorkspaceOverviewMsg::Open);
        assert_eq!(reads(&open_reads).len(), 2);
        let effects = harness.overview(WorkspaceOverviewMsg::FetchAll);
        assert_eq!(handle_fetches(&effects), vec![first, second]);
        let generation = harness.generation();

        let effects = close(&mut harness, [first, second]);
        assert_eq!(handle_fetches(&effects), vec![third]);
        assert_eq!(
            reads(&effects)
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec![third],
            "the reads go on as well"
        );

        let fetched = |repo_id| WorkspaceOverviewReply::Fetched {
            repo_id,
            generation,
            result: Ok(CommandOutput::empty_success("git fetch")),
        };
        for closed in [first, second] {
            assert!(handle_fetches(&harness.reply(fetched(closed))).is_empty());
            let fetch = harness.state.workspace_overview.fetch.as_ref().unwrap();
            assert!(
                fetch.is_fetching(third),
                "a closed tab's reply ends nothing"
            );
        }
        harness.reply(fetched(third));
        assert_eq!(
            harness.state.workspace_overview.last_batch,
            Some(BatchTotals {
                total: 3,
                fetched: 1,
                updated: 0,
                failed: 0,
                skipped: 2,
            })
        );
    }
}
