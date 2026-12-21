//! The workspace overview: row labels, the sort, and keyboard navigation.

use super::super::workspace_overview::{counts_label, last_fetch_label, pull_unavailable};
use crate::view::panels::tests::opening_repo_state;
use crate::view::test_support::{TestBackend, push_test_state, redraw};
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::domain::{HeadTracking, Upstream, UpstreamDivergence};
use gitcomet_core::fetch_summary::FetchSummary;
use gitcomet_state::model::{
    AppState, Loadable, RepoId, RepoIncomingSnapshot, RepoIncomingState, RepoState,
};
use gitcomet_state::store::AppStore;
use gitcomet_state::workspace_overview::{
    FetchOutcome, LastFetch, OverviewRow, OverviewSort, RowState, rows,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

mod review;

fn tab(id: u64, tracking: HeadTracking) -> RepoState {
    let mut repo = opening_repo_state(RepoId(id), Path::new(&format!("/tmp/overview/repo{id}")));
    repo.open = Loadable::Ready(());
    repo.incoming = RepoIncomingState::Current(RepoIncomingSnapshot {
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
    assert!(cx.debug_bounds("workspace_sync_preview").is_some());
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

fn largest_font(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) {
    cx.update(|_, app| {
        gitcomet_ui_kit::globals::set(
            app,
            crate::appearance::Appearance {
                density: crate::appearance::UiDensity::Spacious,
                ui_font_size_px: 24,
                ..crate::appearance::Appearance::default()
            },
        );
        view.update(app, |this, cx| this.notify_font_preferences_changed(cx));
    });
}

fn assert_whole_rows(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let height = cx
        .debug_bounds("workspace_sync_viewport")
        .unwrap()
        .size
        .height;
    let row = cx.debug_bounds(selector).unwrap().size.height;
    let visible = (height / row).round();
    assert!(visible >= 2., "Only {visible} rows fit");
    assert!(
        (height - row * visible).abs() <= gpui::px(1.),
        "The table clips a row of height {row:?} at {height:?}"
    );
}

#[gpui::test]
fn repository_columns_align_and_actions_fit_at_small_and_large_widths(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{px, size};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.simulate_resize(size(px(1400.), px(860.)));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state(), cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx)
            });
        });
    });
    redraw(cx);
    let bounds = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let title = bounds(cx, "workspace_sync_title");
    let heading = bounds(cx, "workspace_heading_repository");
    let repo = bounds(cx, "workspace_repository_0");
    assert_eq!(title.left(), repo.left());
    assert_eq!(heading.left(), repo.left());
    assert!(repo.size.width >= px(165.0), "{repo:?}");
    let status = bounds(cx, "workspace_tracking_1");
    assert_eq!(
        bounds(cx, "workspace_heading_tracking").left(),
        status.left()
    );
    let last = bounds(cx, "workspace_last_fetch_1");
    assert_eq!(
        bounds(cx, "workspace_heading_last_fetch").left(),
        last.left()
    );
    assert!(last.right() < bounds(cx, "workspace_row_actions_1").left());
    for width in [820., 600., 430.] {
        cx.simulate_resize(size(px(width), px(520.)));
        redraw(cx);
        let dialog = bounds(cx, "workspace_overview_dialog");
        let close = bounds(cx, "workspace_overview_close");
        let fetch = bounds(cx, "workspace_overview_fetch_all");
        let actions = bounds(cx, "workspace_row_actions_0");
        assert_whole_rows(cx, "workspace_overview_row_0");
        assert!(
            dialog.left() >= px(0.) && dialog.right() <= px(width),
            "{width}: {dialog:?}"
        );
        assert!(dialog.bottom() <= px(520.), "{width}: {dialog:?}");
        assert!(actions.right() <= dialog.right(), "{width}: {actions:?}");
        assert!(close.right() < fetch.left() || close.bottom() < fetch.top());
        assert_eq!(close.left(), bounds(cx, "workspace_sync_title").left());
    }
    largest_font(cx, &view);
    cx.simulate_resize(size(px(855.), px(260.)));
    redraw(cx);
    let viewport = bounds(cx, "workspace_sync_viewport");
    let row = bounds(cx, "workspace_overview_row_0");
    let actions = bounds(cx, "workspace_row_actions_0");
    assert!(row.top() >= viewport.top() - px(1.));
    assert!(
        row.bottom() <= viewport.bottom() + px(1.),
        "{row:?} in {viewport:?}"
    );
    assert!(actions.bottom() <= row.bottom());
    assert!(bounds(cx, "workspace_overview_sort").bottom() <= viewport.top());
    assert!(bounds(cx, "workspace_sync_preview").top() >= viewport.bottom());
}

#[test]
fn keyboard_selection_follows_the_repository_when_its_attention_order_changes() {
    let mut ui = super::super::workspace_overview::State::default();
    let mut listed = rows(&state(), OverviewSort::NeedsAttention);
    ui.selected = 1;
    let original = listed[1].repo_id;
    ui.restore_selection(&listed);
    listed.swap(0, 1);
    ui.restore_selection(&listed);
    assert_eq!(listed[ui.selected].repo_id, original);
    listed.remove(0);
    ui.restore_selection(&listed);
    assert_eq!(ui.selected, 0);
}
