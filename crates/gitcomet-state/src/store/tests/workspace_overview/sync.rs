use super::*;
use crate::workspace_sync::{
    SyncAction, SyncCompletion, SyncEffect, SyncJob, SyncPhase, SyncReply, WorkspaceSync,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::workspace_sync::{
    BranchSyncPlan, BranchSyncResult, BranchSyncStatus, BranchTarget, RepositorySyncPreview,
    SyncFetchMode,
};

fn jobs(effects: Vec<Effect>) -> Vec<SyncEffect> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::WorkspaceOverview(WorkspaceOverviewEffect::Sync(effect)) => Some(effect),
            _ => None,
        })
        .collect()
}

fn step(h: &mut Harness, action: SyncAction) -> Vec<SyncEffect> {
    jobs(h.overview(WorkspaceOverviewMsg::Sync(action)))
}

fn sync(h: &Harness) -> &WorkspaceSync {
    h.state.workspace_overview.sync.as_deref().unwrap()
}

fn respond(h: &mut Harness, effect: &SyncEffect, completion: SyncCompletion) -> Vec<SyncEffect> {
    jobs(h.reply(WorkspaceOverviewReply::Sync(SyncReply {
        generation: effect.generation,
        repo_id: effect.repo_id,
        completion,
    })))
}

fn resolved(h: &mut Harness, effect: &SyncEffect, path: &str) -> Vec<SyncEffect> {
    assert!(matches!(effect.job, SyncJob::Resolve));
    respond(h, effect, SyncCompletion::Resolved(Ok(path.into())))
}

fn branch(name: &str, suggestion: bool) -> BranchSyncPlan {
    BranchSyncPlan {
        name: name.to_string(),
        local: CommitId(ZERO.into()),
        worktrees: vec![],
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: name.into(),
        }),
        status: BranchSyncStatus::Ready(BranchTarget {
            commit: CommitId(A.into()),
            tracking_ref: format!("refs/remotes/origin/{name}"),
            incoming: 2,
            set_upstream: suggestion,
            remote_stamp: 42,
            alternative_refs: vec![],
        }),
    }
}

fn previewed(h: &mut Harness, job: &SyncEffect, branches: Vec<BranchSyncPlan>) -> Vec<SyncEffect> {
    let SyncJob::Preview { common_dir, .. } = &job.job else {
        panic!()
    };
    respond(
        h,
        job,
        SyncCompletion::Previewed(Ok(Arc::new(RepositorySyncPreview {
            common_dir: common_dir.clone(),
            fetch: Some(Ok(())),
            branches,
            issues: Vec::new(),
        }))),
    )
}

fn applied(h: &mut Harness, job: &SyncEffect, result: BranchSyncResult) -> Vec<SyncEffect> {
    let SyncJob::Apply { index, .. } = job.job else {
        panic!()
    };
    respond(
        h,
        job,
        SyncCompletion::Applied {
            index,
            result: Ok(result),
        },
    )
}

#[test]
fn discovery_groups_linked_tabs_before_fetching_and_prefers_a_live_checkout() {
    let mut h = Harness::new();
    h.tab(1);
    let live = h.live(2);
    h.tab(3);
    h.tab(4);
    let first = step(&mut h, SyncAction::Preview);
    assert_eq!(first.len(), 2);
    let third = resolved(&mut h, &first[0], "/shared").remove(0);
    let fourth = resolved(&mut h, &first[1], "/shared").remove(0);
    assert!(resolved(&mut h, &third, "/other").is_empty());
    let fetches = resolved(&mut h, &fourth, "/last");
    assert_eq!(fetches.len(), 2);
    assert_eq!(fetches[0].repo_id, live);
    assert!(matches!(
        fetches[0].job,
        SyncJob::Preview {
            mode: SyncFetchMode::Interactive,
            ..
        }
    ));
    assert!(matches!(
        fetches[1].job,
        SyncJob::Preview {
            mode: SyncFetchMode::Background,
            ..
        }
    ));
    assert_eq!(sync(&h).repositories[0].tabs.len(), 2);
    let remaining = previewed(&mut h, &fetches[1], vec![]);
    assert_eq!(remaining.len(), 1);
    assert!(previewed(&mut h, &fetches[0], vec![]).is_empty());
    assert!(previewed(&mut h, &remaining[0], vec![]).is_empty());
    assert_eq!(sync(&h).phase, SyncPhase::Review);
    assert_eq!(sync(&h).repositories.len(), 3);
    h.overview(WorkspaceOverviewMsg::Open);
    assert!(h.overview(WorkspaceOverviewMsg::FetchAll).is_empty());
}

#[test]
fn palette_fetch_all_replaces_a_closed_review_but_never_overlaps_a_running_preview() {
    let mut h = Harness::new();
    let id = h.live(1);
    h.overview(WorkspaceOverviewMsg::Open);
    let resolve = step(&mut h, SyncAction::Preview).remove(0);
    let job = resolved(&mut h, &resolve, "/shared").remove(0);
    h.overview(WorkspaceOverviewMsg::Close);
    assert!(h.overview(WorkspaceOverviewMsg::FetchAll).is_empty());
    assert!(h.state.workspace_overview.fetch.is_none());
    previewed(&mut h, &job, vec![branch("a", false)]);
    let generation = sync(&h).generation;
    assert!(!h.overview(WorkspaceOverviewMsg::FetchAll).is_empty());
    assert!(h.state.workspace_overview.sync.is_none());
    assert!(
        h.state
            .workspace_overview
            .fetch
            .as_ref()
            .unwrap()
            .is_fetching(id)
    );
    assert!(
        step(
            &mut h,
            SyncAction::Apply {
                generation,
                selected: vec![(id, 0)],
                unsaved: vec![]
            }
        )
        .is_empty()
    );
}

#[test]
fn closing_after_a_preview_keeps_the_parked_refresh_queue() {
    let mut h = Harness::new();
    for i in 1..=4 {
        h.tab(i);
    }
    let first = step(&mut h, SyncAction::Preview);
    let third = resolved(&mut h, &first[0], "/shared").remove(0);
    let fourth = resolved(&mut h, &first[1], "/shared").remove(0);
    resolved(&mut h, &third, "/shared");
    let fetch = resolved(&mut h, &fourth, "/shared").remove(0);
    previewed(&mut h, &fetch, vec![branch("a", false)]);
    assert_eq!(h.state.workspace_overview.read_queue.len(), 2);
    step(
        &mut h,
        SyncAction::Back {
            generation: fetch.generation,
        },
    );
    h.overview(WorkspaceOverviewMsg::Close);
    assert_eq!(h.state.workspace_overview.read_queue.len(), 2);
    let effects = h.overview(WorkspaceOverviewMsg::FetchAll);
    assert_eq!(handle_fetches(&effects), [RepoId(1)]);
    assert_eq!(
        h.state
            .workspace_overview
            .fetch
            .as_ref()
            .unwrap()
            .totals
            .total,
        1
    );
}

#[test]
fn retrying_a_failed_preview_refreshes_every_linked_tab_including_new_ones() {
    let mut h = Harness::new();
    let id = h.tab(1);
    let resolve = step(&mut h, SyncAction::Preview).remove(0);
    let job = resolved(&mut h, &resolve, "/shared").remove(0);
    let live = h.live(2);
    h.repo(live).common_dir = Some(Arc::from(Path::new("/shared")));
    let parked = h.tab(3);
    h.state
        .workspace_overview
        .set_readout_for_test(parked, Ok(readout(tracking(1, 0), "/shared")));
    respond(
        &mut h,
        &job,
        SyncCompletion::Previewed(Ok(Arc::new(RepositorySyncPreview {
            common_dir: "/shared".into(),
            fetch: Some(Err("offline".into())),
            branches: vec![],
            issues: vec![],
        }))),
    );
    for tab in [id, live, parked] {
        assert!(h.repo(tab).last_fetch.as_ref().unwrap().failed());
    }
    assert!(h.state.workspace_overview.reads_in_flight.contains(&parked));
    h.overview(WorkspaceOverviewMsg::Close);
    let effects = h.overview(WorkspaceOverviewMsg::FetchAll);
    assert_eq!(live_fetches(&effects), [live]);
    assert!(handle_fetches(&effects).is_empty());
    assert!(
        rows(&h.state, OverviewSort::TabOrder)
            .iter()
            .all(|row| row.fetching)
    );
    assert!(
        h.overview(WorkspaceOverviewMsg::Fetch { repo_id: parked })
            .is_empty()
    );
    assert_eq!(
        h.state
            .workspace_overview
            .fetch
            .as_ref()
            .unwrap()
            .totals
            .total,
        1
    );
    h.live_fetch_finished(live, "");
    for tab in [id, live, parked] {
        assert!(!h.repo(tab).last_fetch.as_ref().unwrap().failed());
    }
    assert_eq!(h.state.workspace_overview.read_queue, [id, parked]);
}

fn review(h: &mut Harness, branches: Vec<BranchSyncPlan>) -> (u64, RepoId) {
    let id = h.live(1);
    let resolve = step(h, SyncAction::Preview).remove(0);
    let job = resolved(h, &resolve, "/shared").remove(0);
    previewed(h, &job, branches);
    (job.generation, id)
}

#[test]
fn bulk_selection_cannot_opt_into_suggestions_or_skips() {
    let mut h = Harness::new();
    let mut blocked = branch("ahead", false);
    blocked.status = BranchSyncStatus::Ahead(1);
    let (generation, repo_id) = review(
        &mut h,
        vec![
            branch("a", false),
            branch("b", false),
            branch("suggestion", true),
            blocked,
        ],
    );
    let selected = |h: &Harness| {
        sync(h).repositories[0]
            .rows
            .iter()
            .map(|row| row.selected)
            .collect::<Vec<_>>()
    };
    assert_eq!(selected(&h), [true, true, false, false]);
    let toggle = |index| SyncAction::Toggle {
        generation,
        repo_id,
        index,
    };
    step(&mut h, toggle(0));
    step(&mut h, toggle(3));
    assert_eq!(selected(&h), [false, true, false, false]);
    step(
        &mut h,
        SyncAction::ToggleSafe {
            generation,
            repo_id: Some(repo_id),
        },
    );
    assert_eq!(selected(&h), [true, true, false, false]);
    step(
        &mut h,
        SyncAction::ToggleSafe {
            generation,
            repo_id: None,
        },
    );
    assert_eq!(selected(&h), [false, false, false, false]);
    step(&mut h, toggle(2));
    let jobs = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: vec![(repo_id, 2)],
            unsaved: vec![],
        },
    );
    assert_eq!(jobs.len(), 1);
    assert!(matches!(jobs[0].job, SyncJob::Apply { index: 2, .. }));
    assert!(applied(&mut h, &jobs[0], BranchSyncResult::Updated).is_empty());
    assert_eq!(sync(&h).phase, SyncPhase::Finished);
}

#[test]
fn stale_and_duplicate_replies_never_skip_another_reviewed_branch() {
    let mut h = Harness::new();
    let (generation, repo_id) = review(
        &mut h,
        vec![branch("a", false), branch("b", false), branch("c", false)],
    );
    assert!(
        step(
            &mut h,
            SyncAction::Apply {
                generation: generation + 1,
                selected: (0..3).map(|i| (repo_id, i)).collect(),
                unsaved: vec![]
            }
        )
        .is_empty()
    );
    let first = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: (0..3).map(|i| (repo_id, i)).collect(),
            unsaved: vec![],
        },
    );
    assert_eq!(first.len(), 1);
    let next = applied(&mut h, &first[0], BranchSyncResult::Skipped("Moved".into()));
    assert_eq!(next.len(), 1);
    assert!(applied(&mut h, &first[0], BranchSyncResult::Updated).is_empty());
    assert!(step(&mut h, SyncAction::Cancel { generation }).is_empty());
    assert!(sync(&h).running());
    assert!(applied(&mut h, &next[0], BranchSyncResult::Updated).is_empty());
    let s = sync(&h);
    assert_eq!(s.phase, SyncPhase::Finished);
    let rows = &s.repositories[0].rows;
    assert_eq!(
        rows[0].result,
        Some(BranchSyncResult::Skipped("Moved".into()))
    );
    assert_eq!(rows[1].result, Some(BranchSyncResult::Updated));
    assert!(matches!(rows[2].result, Some(BranchSyncResult::Skipped(_))));
}

#[test]
fn application_respects_unsaved_buffers_without_blocking_another_branch() {
    let mut h = Harness::new();
    let mut active = branch("main", false);
    active.worktrees.push("/checkout".into());
    let (generation, repo_id) = review(&mut h, vec![active, branch("elsewhere", false)]);
    let jobs = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: vec![(repo_id, 0), (repo_id, 1)],
            unsaved: vec!["/checkout".into()],
        },
    );
    assert_eq!(jobs.len(), 1);
    assert!(matches!(jobs[0].job, SyncJob::Apply { index: 1, .. }));
    assert!(
        matches!(&sync(&h).repositories[0].rows[0].result,Some(BranchSyncResult::Skipped(reason)) if reason.contains("unsaved"))
    );
    applied(&mut h, &jobs[0], BranchSyncResult::Updated);
    assert_eq!(sync(&h).phase, SyncPhase::Finished);
}

#[test]
fn the_real_store_fetches_once_per_repository_and_honors_the_review() {
    use crate::store::tests::worktree_redirect::{
        open_repo_and_wait, repo_with_linked_worktree, wait_until,
    };
    let (dir, work, linked) = repo_with_linked_worktree();
    let origin = dir.path().join("remote.git");
    run_git(
        &work,
        &["clone", "-q", "--bare", ".", origin.to_str().unwrap()],
    );
    run_git(
        &work,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    run_git(&work, &["branch", "skip", "feature"]);
    run_git(&work, &["branch", "inactive", "feature"]);
    let outside = dir.path().join("outside");
    run_git(
        &work,
        &[
            "worktree",
            "add",
            "-b",
            "outside",
            outside.to_str().unwrap(),
            "feature",
        ],
    );
    fs::write(outside.join("b.txt"), "keep").unwrap();
    for name in ["main", "feature", "skip", "inactive", "outside"] {
        run_git(
            &work,
            &["config", &format!("branch.{name}.remote"), "origin"],
        );
        run_git(
            &work,
            &["config", &format!("branch.{name}.merge"), "refs/heads/main"],
        );
    }
    fs::write(linked.join("a.txt"), "local edit\n").unwrap();
    let (store, _events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    open_repo_and_wait(&store, &work);
    let linked_id = open_repo_and_wait(&store, &linked);
    let target = gitcomet_core::domain::DiffTarget::working_tree(
        "a.txt".into(),
        gitcomet_core::domain::DiffArea::Unstaged,
    );
    wait_until("local edit", || {
        store.snapshot().repos.iter().any(|r| r.id == linked_id &&
            matches!(&r.status, Loadable::Ready(status) if status.unstaged.iter().any(|file| file.path == Path::new("a.txt"))))
    });
    store.dispatch(Msg::SelectDiff {
        repo_id: linked_id,
        target: target.clone(),
    });
    let selected_rev = || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|r| r.id == linked_id && r.diff_state.diff_target.as_ref() == Some(&target))
            .map(|r| r.external_checkout_rev)
    };
    wait_until("selected worktree diff", || selected_rev().is_some());
    let before = selected_rev().unwrap();
    let send = |action| store.dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::Sync(action)));
    let snapshot = || store.snapshot().workspace_overview.sync.clone();
    send(SyncAction::Preview);
    wait_until("workspace preview", || {
        snapshot().is_some_and(|s| s.phase == SyncPhase::Review)
    });
    wait_until("preview refreshed the selected diff", || {
        selected_rev().is_some_and(|rev| rev > before)
    });
    let reviewed = selected_rev().unwrap();
    let preview = snapshot().unwrap();
    assert_eq!(preview.repositories.len(), 1, "{preview:?}");
    assert_eq!(preview.repositories[0].tabs.len(), 2);
    assert_eq!(preview.selected().count(), 3, "{preview:?}");
    assert!(
        store
            .snapshot()
            .repos
            .iter()
            .all(|tab| tab.last_fetch.as_ref().is_some_and(|last| !last.failed()))
    );
    assert!(!linked.join("b.txt").exists());
    let repo = &preview.repositories[0];
    let index = repo
        .entries()
        .position(|(plan, _)| plan.name == "skip")
        .unwrap();
    send(SyncAction::Toggle {
        generation: preview.generation,
        repo_id: repo.id,
        index,
    });
    send(SyncAction::Apply {
        generation: preview.generation,
        selected: preview
            .selected_rows()
            .into_iter()
            .filter(|&(_, i)| i != index)
            .collect(),
        unsaved: vec![],
    });
    wait_until("fast-forwards", || {
        snapshot().is_some_and(|s| s.phase == SyncPhase::Finished)
    });
    wait_until("fast-forward refreshed the selected diff", || {
        selected_rev().is_some_and(|rev| rev > reviewed)
    });
    assert_eq!(
        fs::read_to_string(linked.join("a.txt")).unwrap(),
        "local edit\n"
    );
    let finished = snapshot().unwrap();
    assert_eq!(
        finished
            .entries()
            .filter(|(_, r)| matches!(r.result, Some(BranchSyncResult::Updated)))
            .count(),
        2,
        "{finished:?}"
    );
    assert_eq!(
        fs::read_to_string(linked.join("b.txt")).unwrap().trim(),
        "two"
    );
    assert_eq!(fs::read_to_string(outside.join("b.txt")).unwrap(), "keep");
    let id = |name: &str| {
        let out = gitcomet_core::test_support::git_fixture::git_command()
            .current_dir(&work)
            .args(["rev-parse", name])
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    assert_eq!(id("inactive"), id("main"));
    assert_eq!(id("feature"), id("main"));
    assert_eq!(id("skip"), id("main~1"));
    assert_eq!(id("outside"), id("main~1"));
}

#[test]
fn closing_the_last_tab_prevents_new_writes_and_retains_an_interruption_result() {
    let mut h = Harness::new();
    let (generation, repo_id) = review(&mut h, vec![branch("a", false), branch("b", false)]);
    let j = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: vec![(repo_id, 0), (repo_id, 1)],
            unsaved: vec![],
        },
    )
    .remove(0);
    h.send(Msg::CloseRepo { repo_id });
    assert!(j.cancellation.is_cancelled());
    assert!(
        applied(
            &mut h,
            &j,
            BranchSyncResult::RecoveryRequired("Interrupted".into())
        )
        .is_empty()
    );
    let s = sync(&h);
    assert_eq!(s.phase, SyncPhase::Finished);
    let rows = &s.repositories[0].rows;
    assert!(matches!(
        rows[0].result,
        Some(BranchSyncResult::RecoveryRequired(_))
    ));
    assert!(matches!(rows[1].result, Some(BranchSyncResult::Skipped(_))));
}

#[test]
fn cancelling_during_discovery_cancels_waiting_workers_and_never_fetches() {
    let mut h = Harness::new();
    for i in 1..=4 {
        h.tab(i);
    }
    let jobs = step(&mut h, SyncAction::Preview);
    assert_eq!(jobs.len(), 2);
    step(
        &mut h,
        SyncAction::Cancel {
            generation: jobs[0].generation,
        },
    );
    for job in &jobs {
        assert!(job.cancellation.is_cancelled());
        assert!(resolved(&mut h, job, "/same").is_empty());
    }
    assert_eq!(sync(&h).phase, SyncPhase::Finished);
    assert!(
        sync(&h)
            .repositories
            .iter()
            .all(|r| matches!(r.stage, crate::workspace_sync::RepositoryStage::Failed(_)))
    );
}

#[test]
fn a_new_parked_read_waits_for_the_previous_request_and_ignores_duplicates() {
    let mut h = Harness::new();
    let id = h.tab(1);
    let (repo_id, request) = reads(&h.overview(WorkspaceOverviewMsg::Open))[0];
    assert_eq!(repo_id, id);
    let first = step(&mut h, SyncAction::Preview).remove(0);
    let fetch = resolved(&mut h, &first, "/shared").remove(0);
    previewed(&mut h, &fetch, vec![branch("main", false)]);
    assert_eq!(h.state.workspace_overview.reads_in_flight.len(), 1);
    let old = || WorkspaceOverviewReply::Read {
        repo_id,
        request,
        result: Ok(readout(tracking(1, 0), "/shared")),
    };
    let second = reads(&h.reply(old()));
    assert_eq!(second.len(), 1);
    assert!(h.reply(old()).is_empty());
    assert!(h.state.workspace_overview.is_reading(repo_id));
}

#[test]
fn results_report_unselected_branches_and_incomplete_upstream_setup_separately() {
    let mut h = Harness::new();
    let mut current = branch("current", false);
    current.status = BranchSyncStatus::Current;
    let mut skipped = branch("diverged", false);
    skipped.status = BranchSyncStatus::Diverged(UpstreamDivergence {
        ahead: 1,
        behind: 4,
    });
    let (generation, repo_id) = review(
        &mut h,
        vec![branch("a", true), branch("b", true), skipped, current],
    );
    step(
        &mut h,
        SyncAction::Toggle {
            generation,
            repo_id,
            index: 0,
        },
    );
    let j = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: vec![(repo_id, 0)],
            unsaved: vec![],
        },
    )
    .remove(0);
    applied(
        &mut h,
        &j,
        BranchSyncResult::UpstreamFailed("config busy".into()),
    );
    assert_eq!(
        sync(&h).totals().label(),
        "1 updated · 1 up to date · 1 skipped · 1 not selected · 1 issue"
    );
    assert_eq!(sync(&h).repositories[0].totals(), sync(&h).totals());
}

#[test]
fn a_new_preview_rejects_replies_and_selections_from_an_old_review() {
    let mut h = Harness::new();
    let (generation, repo_id) = review(&mut h, vec![branch("old", false)]);
    step(&mut h, SyncAction::Back { generation });
    let resolve = step(&mut h, SyncAction::Preview).remove(0);
    let mut stale = resolve.clone();
    stale.generation = generation;
    assert!(resolved(&mut h, &stale, "/wrong").is_empty());
    let fetch = resolved(&mut h, &resolve, "/shared").remove(0);
    previewed(&mut h, &fetch, vec![branch("new", false)]);
    step(
        &mut h,
        SyncAction::Toggle {
            generation,
            repo_id,
            index: 0,
        },
    );
    assert_eq!(sync(&h).selected().next().unwrap().name, "new");
    assert!(
        step(
            &mut h,
            SyncAction::Apply {
                generation,
                selected: vec![(repo_id, 0)],
                unsaved: vec![]
            }
        )
        .is_empty()
    );
    assert_eq!(sync(&h).phase, SyncPhase::Review);
}

#[test]
fn applying_refreshes_a_worktree_opened_from_the_review_and_later_parked() {
    let mut h = Harness::new();
    let mut b = branch("linked", false);
    b.worktrees.push("/tmp/repo2".into());
    let (generation, id) = review(&mut h, vec![b]);
    let linked = h.tab(2);
    let another = h.tab(3);
    h.repo(another).common_dir = Some(Arc::from(Path::new("/shared")));
    let unrelated = h.tab(4);
    let job = step(
        &mut h,
        SyncAction::Apply {
            generation,
            selected: vec![(id, 0)],
            unsaved: vec![],
        },
    )
    .remove(0);
    applied(&mut h, &job, BranchSyncResult::Updated);
    assert!(h.state.workspace_overview.is_reading(linked));
    assert!(h.state.workspace_overview.is_reading(another));
    assert!(!h.state.workspace_overview.is_reading(unrelated));
}

#[test]
fn a_confirmation_from_before_a_toggle_never_includes_the_new_checkout() {
    let mut h = Harness::new();
    let mut checkout = branch("main", true);
    checkout.worktrees.push("/checkout".into());
    let (generation, repo_id) = review(&mut h, vec![checkout, branch("inactive", false)]);
    let confirm = SyncAction::Apply {
        generation,
        selected: sync(&h).selected_rows(),
        unsaved: vec![],
    };
    step(
        &mut h,
        SyncAction::Toggle {
            generation,
            repo_id,
            index: 0,
        },
    );
    assert!(step(&mut h, confirm).is_empty());
    assert_eq!(sync(&h).phase, SyncPhase::Review);
    assert_eq!(sync(&h).selected().count(), 2);
}

#[test]
fn cancelling_a_partially_fetched_preview_does_not_count_any_branch_updates() {
    let mut h = Harness::new();
    h.live(1);
    h.tab(2);
    let resolve = step(&mut h, SyncAction::Preview);
    assert!(resolved(&mut h, &resolve[0], "/one").is_empty());
    let jobs = resolved(&mut h, &resolve[1], "/two");
    previewed(&mut h, &jobs[0], vec![branch("a", false)]);
    assert_eq!(sync(&h).phase, SyncPhase::Previewing);
    step(
        &mut h,
        SyncAction::Cancel {
            generation: jobs[0].generation,
        },
    );
    assert!(previewed(&mut h, &jobs[1], vec![branch("b", false)]).is_empty());
    assert_eq!(sync(&h).phase, SyncPhase::Finished);
    assert!(sync(&h).cancelled);
    assert_eq!(sync(&h).totals().selected, 0);
    assert_eq!(sync(&h).totals().done, 0);
}
