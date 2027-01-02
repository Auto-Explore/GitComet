//! The workspace overview: row labels, the sort, and keyboard navigation.

use super::super::workspace_overview::{counts_label, last_fetch_label, pull_unavailable};
use crate::view::panels::tests::opening_repo_state;
use crate::view::test_support::{TestBackend, push_test_state, redraw};
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::domain::{HeadTracking, Upstream, UpstreamDivergence};
use gitcomet_core::fetch_summary::FetchSummary;
use gitcomet_state::model::{
    AppState, Loadable, RepoId, RepoState, RepoTrackingSnapshot, RepoTrackingState,
};
use gitcomet_state::store::AppStore;
use gitcomet_state::workspace_overview::{
    FetchOutcome, LastFetch, OverviewRow, OverviewSort, RowState, rows,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

fn tab(id: u64, tracking: HeadTracking) -> RepoState {
    let mut repo = opening_repo_state(RepoId(id), Path::new(&format!("/tmp/overview/repo{id}")));
    repo.open = Loadable::Ready(());
    repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
        tracking,
        checked_at: SystemTime::UNIX_EPOCH,
    });
    repo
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

fn state() -> Arc<AppState> {
    Arc::new(AppState {
        repos: vec![
            tab(1, HeadTracking::Detached),
            tab(2, tracking(0, 0)),
            tab(3, tracking(4, 1)),
        ],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    })
}

fn row(state: RowState, divergence: Option<UpstreamDivergence>) -> OverviewRow {
    OverviewRow {
        repo_id: RepoId(1),
        path: PathBuf::from("/tmp/overview/repo1"),
        branch: Some("main".into()),
        state,
        divergence,
        dirty_files: Some(0),
        last_fetch: None,
        live: true,
        fetching: false,
        queued: false,
    }
}

#[test]
fn rows_label_their_counts_state_and_last_fetch() {
    let behind = Some(UpstreamDivergence {
        ahead: 1,
        behind: 3,
    });
    assert_eq!(counts_label(&row(RowState::Tracking, behind)), "↓3 ↑1");
    assert_eq!(
        counts_label(&row(
            RowState::Tracking,
            Some(UpstreamDivergence {
                ahead: 0,
                behind: 0
            })
        )),
        "in sync"
    );
    assert_eq!(counts_label(&row(RowState::Detached, None)), "detached");
    assert_eq!(
        counts_label(&row(RowState::NoUpstream, None)),
        "no upstream"
    );

    let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7200);
    let mut fetched = row(RowState::Tracking, behind);
    assert_eq!(last_fetch_label(&fetched, now), "Not fetched this session");
    fetched.last_fetch = Some(LastFetch {
        at: now - std::time::Duration::from_secs(300),
        outcome: FetchOutcome::Fetched(FetchSummary {
            updated: 2,
            tags: 3,
            ..FetchSummary::default()
        }),
    });
    assert_eq!(
        last_fetch_label(&fetched, now),
        "2 updated, 3 tags · 5m ago"
    );
    fetched.queued = true;
    assert_eq!(last_fetch_label(&fetched, now), "Queued");
}

#[test]
fn pull_says_why_it_cannot_run() {
    let behind = Some(UpstreamDivergence {
        ahead: 0,
        behind: 3,
    });
    assert_eq!(pull_unavailable(&row(RowState::Tracking, behind)), None);
    let mut parked = row(RowState::Tracking, behind);
    parked.live = false;
    assert_eq!(
        pull_unavailable(&parked),
        Some("Open this repository first.")
    );
    assert_eq!(
        pull_unavailable(&row(RowState::NoUpstream, None)),
        Some("The branch has no upstream. Set one first.")
    );
}

#[test]
fn needs_attention_puts_the_behind_repository_first() {
    let state = state();
    let order = |sort| {
        rows(&state, sort)
            .into_iter()
            .map(|row| row.repo_id.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(OverviewSort::TabOrder), vec![1, 2, 3]);
    assert_eq!(order(OverviewSort::NeedsAttention), vec![3, 1, 2]);
}

#[gpui::test]
fn arrow_keys_walk_the_rows_and_enter_opens_one(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state(), cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx);
            });
        });
    });
    redraw(cx);
    assert!(cx.debug_bounds("workspace_overview_dialog").is_some());
    for row in [
        "workspace_overview_row_0",
        "workspace_overview_row_1",
        "workspace_overview_row_2",
    ] {
        assert!(cx.debug_bounds(row).is_some(), "{row}");
    }

    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .workspace_overview
                .selected
        })
    };
    cx.simulate_keystrokes("down down down");
    assert_eq!(selected(cx), 2, "the selection stops at the last row");
    cx.simulate_keystrokes("up");
    assert_eq!(selected(cx), 1);

    cx.simulate_keystrokes("enter");
    redraw(cx);
    assert!(
        cx.debug_bounds("workspace_overview_dialog").is_none(),
        "Enter opens the repository and closes the overview"
    );
}
