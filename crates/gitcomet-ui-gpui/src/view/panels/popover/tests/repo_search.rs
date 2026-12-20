use crate::view::test_support::TestBackend;
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::commit_search::CommitSearchHit;
use gitcomet_core::domain::CommitId;
use gitcomet_state::model::AppState;
use gitcomet_state::repo_search::{
    RepoSearchHit, RepoSearchState, RepoSearchStatus, RepoSearchTarget,
};
use gitcomet_state::store::AppStore;
use std::sync::Arc;

fn hit(repo: &str, id: &str, time: i64, summary: &str) -> RepoSearchHit {
    RepoSearchHit {
        repo: std::path::PathBuf::from(repo),
        hit: CommitSearchHit {
            id: CommitId(id.into()),
            time,
            author: "Ada".into(),
            summary: summary.into(),
            message: summary.into(),
        },
    }
}

fn searched_state() -> Arc<AppState> {
    let hits = vec![
        hit("/work/api", "aaaa1111", 300, "Fix crash in parser"),
        hit("/work/web", "bbbb2222", 200, "Fix login crash"),
        hit("/work/api", "cccc3333", 100, "Crash report"),
    ];
    let target = |path: &str, hits: &[RepoSearchHit]| RepoSearchTarget {
        path: std::path::PathBuf::from(path),
        status: RepoSearchStatus::Done { more: false },
        common_dir: None,
        hits: Arc::new(hits.iter().map(|hit| hit.hit.clone()).collect()),
    };
    let mut search = RepoSearchState::default();
    search.query = Some(gitcomet_core::commit_search::CommitSearchQuery::new(
        "crash",
    ));
    search.targets = vec![
        target("/work/api", &[hits[0].clone(), hits[2].clone()]),
        target("/work/web", &[hits[1].clone()]),
        RepoSearchTarget {
            path: std::path::PathBuf::from("/work/gone"),
            status: RepoSearchStatus::Failed("The folder no longer exists.".into()),
            common_dir: None,
            hits: Arc::default(),
        },
    ];
    search.hits = Arc::new(hits);
    search.rev = 1;
    Arc::new(AppState {
        repo_search: search,
        ..AppState::test_default()
    })
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn results_list_newest_first_with_counts_failures_and_locate(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let state = searched_state();
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.state = state.clone();
            this.ui_model
                .update(cx, |model, cx| model.set_state(state.clone(), cx));
            this.popover_host
                .update(cx, |host, _| host.state = state.clone());
            this.open_repo_search(window, cx);
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("repo_search_dialog").is_some());
    assert!(cx.debug_bounds("repo_search_hit_0").is_some());
    assert!(cx.debug_bounds("repo_search_hit_2").is_some());
    assert!(cx.debug_bounds("repo_search_failures").is_some());
    assert!(cx.debug_bounds("repo_search_retry").is_some());
    let first = cx.debug_bounds("repo_search_hit_0").unwrap();
    let second = cx.debug_bounds("repo_search_hit_1").unwrap();
    assert!(first.origin.y < second.origin.y, "newest first");
    assert_eq!(
        crate::view::repo_search::summary_line(&state.repo_search),
        "Commits: 3 · Matching repositories: 2"
    );

    click(cx, "repo_search_hit_1");
    click(cx, "repo_search_locate");
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            assert!(
                !this.popover_host.read(cx).is_open(),
                "Locate closes the panel"
            );
            assert!(
                this.pending_repo_open_reservations
                    .contains_key(std::path::Path::new("/work/web")),
                "Locate opens the hit's repository"
            );
        });
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            assert!(this.back_to_search_results(window, cx));
            assert!(
                this.popover_host
                    .read(cx)
                    .is_kind_open(&PopoverKind::RepoSearch),
                "Back returns to the results"
            );
            assert!(
                !this.back_to_search_results(window, cx),
                "only the first Back after Locate"
            );
        });
    });
}
