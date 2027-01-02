use super::*;

mod window;
use crate::view::lane_colors::LaneFocus;
use gitcomet_core::domain::{LogPage, RepoStatus, WorktreeDirtySummary};
use gitcomet_core::services::{CancellationToken, HistoryReadRequest, HistoryReadResult};

pub(in super::super) fn mount(
    cx: &mut gpui::TestAppContext,
    page: Arc<LogPage>,
) -> (
    Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    AppState,
    AppStore,
) {
    let (store, events) = AppStore::new_test(Arc::new(BlockingBackend));
    let store_for_test = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/history-refresh-viewport"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.history_state.history_scope = LogScope::AllBranches;
    repo.history_state.log = Loadable::Ready(page);
    repo.history_state.log_rev = 1;
    let state = AppState {
        repos: vec![repo],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };
    store_for_test.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|_, app| {
        view.read(app).ui_model.clone().update(app, |model, cx| {
            model.set_state(Arc::new(state.clone()), cx)
        });
    });
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "history layout", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history.history_cache.is_some()
                && history.history_scroll.0.borrow().last_item_size.is_some()
        })
    });
    // The first frames ask for the sidebar's data, whose loads fail here. The
    // worker sends itself each failure, which the second barrier covers.
    for _ in 0..2 {
        store_for_test
            .barrier_for_test()
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
    }
    (view, cx, state, store_for_test)
}

fn commits(count: usize) -> Vec<Commit> {
    (0..count)
        .map(|ix| commit(&format!("c{ix}"), &[], &format!("commit {ix}")))
        .collect()
}

fn top(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>) -> (CommitId, Pixels) {
    cx.update(|_, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, _| {
            if let Some(shown) = &history.indexed.presentation {
                let scroll = history.scroll_interaction.borrow();
                let logical = scroll.logical.as_ref().unwrap();
                let crate::view::caches::HistoryListRow::Commit { visible_ix } =
                    history.indexed.plan.row_at(logical.top).unwrap()
                else {
                    panic!("expected commit at indexed viewport top")
                };
                return (
                    shown.graph.projection.commit_id(visible_ix).unwrap(),
                    px(-logical.within as f32),
                );
            }
            let plan = history.ensure_history_list_plan();
            let offset = history.history_scroll.0.borrow().base_handle.offset().y;
            let height = crate::view::rows::history_row_height(history.ui_scale());
            let list_ix = (-offset / height).floor() as usize;
            let crate::view::caches::HistoryListRow::Commit { visible_ix } =
                plan.row_at(list_ix).unwrap()
            else {
                panic!("expected commit at viewport top")
            };
            let cache = history.history_cache.as_ref().unwrap();
            (
                cache.page.commits[cache.base.visible_indices.get(visible_ix).unwrap()]
                    .id
                    .clone(),
                offset + height * list_ix as f32,
            )
        })
    })
}

fn scroll(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>, row: Option<usize>) {
    cx.update(|window, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let handle = history.history_scroll.0.borrow();
        let height = crate::view::rows::history_row_height(history.ui_scale());
        let y = row.map_or(-handle.base_handle.max_offset().y, |row| {
            -(height * row as f32 + px(7.0))
        });
        handle.base_handle.set_offset(point(px(0.0), y));
        window.refresh();
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

/// Park the cache request without completing it, so a real frame is rendered
/// after state changes but before the replacement graph exists.
fn hold_rebuild(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>, state: &AppState) {
    cx.update(|window, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, cx| {
            history.state = Arc::new(state.clone());
            let repo = history.active_repo().unwrap();
            let page = HistoryView::display_log_page_for_repo(repo).unwrap();
            history.history_cache_inflight = Some(HistoryCacheBuildRequest {
                base_request: history.history_base_cache_request_for_repo(repo, &page),
                decoration_request: history.history_decoration_cache_request_for_repo(repo, &page),
            });
            cx.notify();
        });
        window.refresh();
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn release_rebuild(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>) {
    cx.update(|_, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, cx| {
            history.history_cache_inflight = None;
            history.ensure_history_cache(cx);
            cx.notify();
        });
    });
    wait_until(cx, "replacement displayed", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history.history_cache_inflight.is_none()
                && history.pending_history_cache.is_none()
                && history.history_cache.as_ref().is_some_and(|cache| {
                    history
                        .active_repo()
                        .and_then(HistoryView::display_log_page_for_repo)
                        .is_some_and(|page| Arc::ptr_eq(&cache.page, &page))
                })
        })
    });
}

#[gpui::test]
fn deep_refresh_keeps_the_displayed_page_and_respects_scrolling_during_the_build(
    cx: &mut gpui::TestAppContext,
) {
    let page = Arc::new(log_page(commits(50_000), None));
    let (view, cx, mut state, _) = mount(cx, Arc::clone(&page));
    scroll(cx, &view, None);
    let before = top(cx, &view);
    let updated = (0..601)
        .map(|i| commit(&format!("new{i}"), &[], "new"))
        .chain(page.commits.iter().cloned())
        .collect();
    state.repos[0].history_state.log = Loadable::Ready(Arc::new(log_page(updated, None)));
    state.repos[0].history_state.log_rev += 1;
    hold_rebuild(cx, &view, &state);
    assert_eq!(
        top(cx, &view),
        before,
        "the pending frame still shows the old source"
    );
    scroll(cx, &view, Some(49_950));
    let moved = top(cx, &view);
    release_rebuild(cx, &view);
    assert_eq!(
        top(cx, &view),
        moved,
        "restoration must use the latest user scroll"
    );
}

#[gpui::test]
fn interior_reorder_updates_the_graph_and_clicks_use_the_displayed_source(
    cx: &mut gpui::TestAppContext,
) {
    let page = Arc::new(log_page(commits(600), None));
    let (view, cx, mut state, store) = mount(cx, Arc::clone(&page));
    scroll(cx, &view, Some(450));
    let before = top(cx, &view);
    let mut reordered = page.commits.clone();
    reordered.swap(300, 450); // Same length and the same first/last three IDs.
    state.repos[0].history_state.log = Loadable::Ready(Arc::new(log_page(reordered, None)));
    state.repos[0].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    hold_rebuild(cx, &view, &state);
    let bounds = cx.debug_bounds("history_row_450").unwrap();
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    wait_until(cx, "displayed commit selected", |_| {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&before.0)
    });
    release_rebuild(cx, &view);
    assert_eq!(top(cx, &view), before);
}

pub(super) fn dirty(path: &str, head: &str) -> WorktreeDirtySummary {
    WorktreeDirtySummary {
        path: PathBuf::from(path),
        head: Some(CommitId(head.into())),
        branch: Some("side".into()),
        detached: false,
        added: 1,
        modified: 0,
        deleted: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        line_stats: Default::default(),
    }
}

#[gpui::test]
fn pagination_uses_the_laid_out_viewport(cx: &mut gpui::TestAppContext) {
    let (view, cx, state, store) = mount(cx, Arc::new(log_page(commits(600), Some("c599"))));
    let before = state.repos[0].loads_in_flight.clone();
    cx.draw(
        point(px(0.0), px(0.0)),
        gpui::AvailableSpace::min_size(),
        |window, app| {
            let history = view.read(app).main_pane.read(app).history_view.clone();
            history.update(app, |history, cx| {
                let handle = history.history_scroll.0.borrow().base_handle.clone();
                handle.set_offset(point(px(0.0), -handle.max_offset().y));
                let _ = history.render(window, cx);
            });
            store
                .barrier_for_test()
                .recv_timeout(Duration::from_secs(30))
                .unwrap();
            assert_eq!(store.snapshot().repos[0].loads_in_flight, before);
            div()
        },
    );
    scroll(cx, &view, None);
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    assert_ne!(store.snapshot().repos[0].loads_in_flight, before);
}

#[gpui::test]
fn pagination_waits_for_the_new_source_and_uses_its_current_extent(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(600), None)));
    scroll(cx, &view, None);
    state.repos[0].history_state.log =
        Loadable::Ready(Arc::new(log_page(commits(1_000), Some("c999"))));
    state.repos[0].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    let before = state.repos[0].loads_in_flight.clone();
    hold_rebuild(cx, &view, &state);
    for (release, id) in [(false, "c1"), (true, "c2")] {
        if release {
            release_rebuild(cx, &view);
        }
        // A user message is an ordering barrier after the frame's dispatches.
        store.dispatch(Msg::SelectCommit {
            request_id: None,
            repo_id: RepoId(1),
            commit_id: CommitId(id.into()),
        });
        wait_until(cx, "frame dispatches consumed", |_| {
            store.snapshot().repos[0]
                .history_state
                .selected_commit
                .as_ref()
                .is_some_and(|selected| selected.as_ref() == id)
        });
        assert_eq!(
            store.snapshot().repos[0].loads_in_flight,
            before,
            "the previous layout's bottom must not trigger pagination for the new source"
        );
    }
}

#[gpui::test]
fn synthetic_rows_and_deleted_anchors_preserve_the_nearest_surviving_commit(
    cx: &mut gpui::TestAppContext,
) {
    let page = Arc::new(log_page(commits(600), None));
    let (view, cx, mut state, _) = mount(cx, Arc::clone(&page));
    scroll(cx, &view, Some(450));
    let before = top(cx, &view);
    state.repos[0].worktree_dirty = Loadable::Ready(Arc::new(vec![dirty("/wt/one", "c10")]));
    state.repos[0].worktree_dirty_rev += 1;
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    assert_eq!(
        top(cx, &view),
        before,
        "adding a worktree row above must preserve the commit"
    );
    state.repos[0].worktree_dirty = Loadable::Ready(Arc::new(Vec::new()));
    state.repos[0].worktree_dirty_rev += 1;
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    assert_eq!(top(cx, &view), before);
    let mut removed = page.commits.clone();
    removed.remove(450);
    state.repos[0].history_state.log = Loadable::Ready(Arc::new(log_page(removed, None)));
    state.repos[0].history_state.log_rev += 1;
    hold_rebuild(cx, &view, &state);
    release_rebuild(cx, &view);
    // c451 keeps its prior screen coordinate; c449 becomes the partial top row.
    assert_eq!(top(cx, &view), (CommitId("c449".into()), before.1));
}

fn activate_and_check(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    store: &AppStore,
    expected: &(CommitId, Pixels),
) {
    let before = store.snapshot().repos[0].loads_in_flight.clone();
    store.dispatch(Msg::RepoActivated { repo_id: RepoId(1) });
    wait_until(cx, "activation refresh completed", |cx| {
        let state = store.snapshot();
        ensure_history_cache_for_tests(cx, view, Arc::clone(&state));
        assert_eq!(
            &top(cx, view),
            expected,
            "every refresh frame must retain its viewport"
        );
        let loads = &state.repos[0].loads_in_flight;
        loads != &before && !loads.any_in_flight()
    });
}

#[gpui::test]
fn worktree_viewport_anchors_follow_paths_when_status_reorders_and_moves_rows(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, _) = mount(cx, Arc::new(log_page(commits(600), None)));
    state.repos[0].worktree_dirty = Loadable::Ready(Arc::new(vec![
        dirty("/wt/a", "c300"),
        dirty("/wt/b", "c450"),
    ]));
    state.repos[0].worktree_dirty_rev += 1;
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    scroll(cx, &view, Some(451));
    for head in ["c450", "c200"] {
        state.repos[0].worktree_dirty =
            Loadable::Ready(Arc::new(vec![dirty("/wt/b", head), dirty("/wt/a", "c300")]));
        state.repos[0].worktree_dirty_rev += 1;
        ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
        cx.update(|_, app| {
            let entity = view.read(app).main_pane.read(app).history_view.clone();
            entity.update(app, |history, _| {
                let plan = history.ensure_history_list_plan();
                let height = crate::view::rows::history_row_height(history.ui_scale());
                let offset = history.history_scroll.0.borrow().base_handle.offset().y;
                let ix = (-offset / height).floor() as usize;
                let crate::view::caches::HistoryListRow::WorktreeUncommitted {
                    worktree_ix, ..
                } = plan.row_at(ix).unwrap()
                else {
                    panic!("worktree row should stay at the top")
                };
                let Loadable::Ready(dirty) = &history.active_repo().unwrap().worktree_dirty else {
                    unreachable!()
                };
                assert_eq!(dirty[worktree_ix].path, PathBuf::from("/wt/b"));
                assert_eq!(offset + height * ix as f32, px(-7.0));
            });
        });
    }
}

#[gpui::test]
fn activation_through_store_to_render_preserves_the_oldest_commit(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = gitcomet_core::test_support::git_fixture::git_command()
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    let mut stream = String::new();
    for i in 0..6_000 {
        stream.push_str(&format!("commit refs/heads/main\nmark :{}\ncommitter Test <test@example.com> {} +0000\ndata 6\ncommit\n", i + 1, 1_600_000_000 + i));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    stream.push_str("done\n");
    let mut child = gitcomet_core::test_support::git_fixture::git_command()
        .arg("-C")
        .arg(dir.path())
        .args(["fast-import", "--quiet", "--done"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), stream.as_bytes()).unwrap();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    let repo = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let HistoryReadResult::Page { page, snapshot } = repo
        .read_history(
            &LogScope::AllBranches.into(),
            None,
            &Default::default(),
            &HistoryReadRequest::Page {
                limit: 6_000,
                cursor: None,
                snapshot: None,
            },
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap()
    else {
        panic!("initial page")
    };
    let (view, cx, mut state, store) = mount(cx, Arc::clone(&page));
    state.repos[0].spec = repo.spec().clone();
    state.repos[0].history_state.log_snapshot = snapshot;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    store.insert_repo_for_test(RepoId(1), repo);
    ensure_history_cache_for_tests(cx, &view, Arc::new(state));
    scroll(cx, &view, None);
    let expected = top(cx, &view);
    for _ in 0..3 {
        activate_and_check(cx, &view, &store, &expected);
        assert!(
            matches!(&store.snapshot().repos[0].history_state.log, Loadable::Ready(current) if Arc::ptr_eq(current, &page))
        );
    }
}

pub(in super::super) fn indexed_fixture(
    count: usize,
) -> (
    gitcomet_core::history_index::HistoryIndexHandle,
    Vec<Commit>,
) {
    indexed_fixture_with_width(count, 1, false)
}

fn indexed_fixture_with_width(
    count: usize,
    width: usize,
    merge_into_first: bool,
) -> (
    gitcomet_core::history_index::HistoryIndexHandle,
    Vec<Commit>,
) {
    indexed_fixture_with_parents(count, |row| {
        let mut parents = smallvec::SmallVec::new();
        if row + width < count {
            parents.push(row + width);
            if merge_into_first && width > 1 && !row.is_multiple_of(width) {
                parents.push(row + width - row % width);
            }
        }
        parents
    })
}

fn indexed_fixture_with_parents(
    count: usize,
    links: impl Fn(usize) -> smallvec::SmallVec<usize, 2>,
) -> (
    gitcomet_core::history_index::HistoryIndexHandle,
    Vec<Commit>,
) {
    use gitcomet_core::history_index::HistoryIndexBuilder;
    use gitcomet_core::services::HistorySnapshot;
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot(format!("fixture-{count}").into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    let raw = |number: usize| {
        let mut id = [0u8; 20];
        id[..8].copy_from_slice(&(number as u64).to_be_bytes());
        id
    };
    let mut commits = Vec::new();
    for row in 0..count {
        let id = raw(count - row);
        let parents = links(row)
            .into_iter()
            .map(|parent| raw(count - parent))
            .collect::<smallvec::SmallVec<_, 2>>();
        builder
            .push(&id, parents.iter().map(|id| id.as_slice()), false)
            .unwrap();
        commits.push(Commit {
            id: CommitId(gitcomet_core::hex::encode(&id).into()),
            parent_ids: parents
                .iter()
                .map(|id| CommitId(gitcomet_core::hex::encode(id).into()))
                .collect(),
            author: "author".into(),
            summary: "commit".into(),
            time: SystemTime::UNIX_EPOCH,
        });
    }
    (builder.finish(&CancellationToken::new()).unwrap(), commits)
}

fn signature_demand_follows_the_viewport(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (index, commits) = indexed_fixture(600);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|_, app| {
        assert!(history.read(app).signature_debounce.is_none());
        assert!(history.read(app).signature_viewport.is_none());
    });
    state.git_log_settings.verify_commit_signatures = true;
    // Leave tools NotChecked: observe actual viewport messages without running
    // a verifier or replacing this fixture with a backend response.
    if indexed {
        install_index(&mut state, index);
    }
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "signature debounce scheduled", |cx| {
        cx.update(|_, app| {
            let history = history.read(app);
            history.signature_debounce.is_some()
                && (!indexed || history.indexed.presentation.is_some())
        })
    });
    cx.executor().advance_clock(Duration::from_millis(100));
    wait_until(cx, "initial signature viewport", |_| {
        !store.snapshot().repos[0]
            .history_state
            .signature_targets_for_test()
            .is_empty()
    });
    let first = store.snapshot().repos[0]
        .history_state
        .signature_targets_for_test()
        .clone();
    assert_eq!(first.first(), Some(&commits[0].id));
    assert!(first.len() < 60, "offscreen history was scheduled");
    // Two quick scrolls must replace the pending target set, never append the
    // intermediate viewport. The initial demand remains until debounce ends.
    for row in [100, 200] {
        if indexed {
            cx.update(|window, app| {
                history.update(app, |history, cx| {
                    let mut scroll = history.scroll_interaction.borrow_mut();
                    let logical = scroll.logical.as_mut().unwrap();
                    logical.set_position(row as f64 * logical.height);
                    cx.notify();
                });
                window.refresh();
                let _ = window.draw(app);
            });
            cx.run_until_parked();
        } else {
            scroll(cx, &view, Some(row));
        }
    }
    cx.executor().advance_clock(Duration::from_millis(99));
    cx.run_until_parked();
    assert!(Arc::ptr_eq(
        &first,
        store.snapshot().repos[0]
            .history_state
            .signature_targets_for_test()
    ));
    cx.executor().advance_clock(Duration::from_millis(1));
    wait_until(cx, "latest signature viewport", |_| {
        store.snapshot().repos[0]
            .history_state
            .signature_targets_for_test()
            .first()
            == Some(&commits[200].id)
    });
    let current = store.snapshot().repos[0]
        .history_state
        .signature_targets_for_test()
        .clone();
    assert!(!current.contains(&commits[100].id));
    assert!(!current.contains(&commits[300].id));
    let mut disabled = (*store.snapshot()).clone();
    disabled.git_log_settings.verify_commit_signatures = false;
    store.replace_snapshot_for_test(Arc::new(disabled.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(disabled));
    cx.update(|_, app| {
        assert!(history.read(app).signature_debounce.is_none());
        assert!(history.read(app).signature_viewport.is_none());
    });
}

#[gpui::test]
fn fallback_signature_demand_is_debounced_and_disabled_without_a_timer(
    cx: &mut gpui::TestAppContext,
) {
    signature_demand_follows_the_viewport(cx, false);
}

#[gpui::test]
fn indexed_signature_demand_is_debounced_and_disabled_without_a_timer(
    cx: &mut gpui::TestAppContext,
) {
    signature_demand_follows_the_viewport(cx, true);
}

fn logical_top(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> (usize, f64, usize) {
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let scroll = history.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref().unwrap();
        (logical.top, logical.within, logical.total)
    })
}

/// Hands `state` to the store and the view, waits until the indexed list has
/// `total` rows, and returns where it is scrolled to.
fn refresh_indexed(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    store: &AppStore,
    state: &AppState,
    total: usize,
) -> (usize, f64, usize) {
    let snapshot = Arc::new(state.clone());
    store.replace_snapshot_for_test(snapshot.clone());
    set_history_view_state_for_tests(cx, view, snapshot);
    wait_until(cx, "refreshed indexed rows", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some() && logical_top(cx, view).2 == total
    });
    logical_top(cx, view)
}

/// Hands `state` to the store and the view while its diff hides History.
fn refresh_behind_a_diff(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    store: &AppStore,
    state: &AppState,
) {
    let snapshot = Arc::new(state.clone());
    store.replace_snapshot_for_test(snapshot.clone());
    set_history_view_state_for_tests(cx, view, snapshot);
    cx.update(|_, app| {
        let pane = view.read(app).main_pane.read(app);
        assert!(pane.active_content(app) == crate::view::panes::main::MainPaneContent::Diff);
    });
}

/// Publishes `index` in the same frame that first shows `change`.
fn publish_index_with(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    store: &AppStore,
    mut state: AppState,
    index: gitcomet_core::history_index::HistoryIndexHandle,
    change: impl FnOnce(&mut RepoState),
) {
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    // Finish both background builds without drawing another frame.
    cx.skip_drawing();
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|_, app| {
        history.update(app, |history, cx| {
            history.state = Arc::new(state.clone());
            history.ensure_indexed_history(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| history.update(app, |history, cx| history.apply_indexed_history(cx)));
    cx.run_until_parked();

    change(&mut state.repos[0]);
    cx.update(|_, app| {
        history.update(app, |history, cx| {
            history.state = Arc::new(state);
            history.apply_indexed_history(cx);
        });
    });
}

/// Gives `repo` linked worktrees with uncommitted changes, as (name, HEAD).
fn set_dirty_worktrees(repo: &mut RepoState, worktrees: &[(&str, &str)]) {
    let rows = worktrees
        .iter()
        .map(|(name, head)| dirty(&format!("/tmp/{name}-worktree"), head));
    repo.worktree_dirty = Loadable::Ready(Arc::new(rows.collect()));
    repo.worktree_dirty_rev += 1;
}

fn linked_tab(state: &mut AppState, head: &str) -> RepoState {
    state.repos[0].common_dir = Some(Arc::from(Path::new("/tmp/history-refresh-viewport/.git")));
    let mut other = state.repos[0].clone();
    other.id = RepoId(state.repos.len() as u64 + 1);
    other.spec.workdir = PathBuf::from(format!("/tmp/new-linked-worktree-{}", other.id.0));
    other.head_branch = Loadable::Ready("older".into());
    other.head_branch_rev += 1;
    other.branches = Loadable::Ready(Arc::new(vec![branch("older", head)]));
    other.branches_rev += 1;
    other.status = Loadable::Ready(Default::default());
    other.status_rev += 1;
    other
}

fn assert_tip_visible(history: &HistoryView, tip: usize) {
    let height = crate::view::rows::history_row_height(history.ui_scale());
    let top = history.history_scroll_position() / f64::from(f32::from(height));
    let visible = f64::from(history.history_viewport_bounds().unwrap().size.height / height);
    assert!(
        top <= tip as f64 && top + visible >= (tip + 1) as f64,
        "tip {tip} outside viewport starting at {top} with {visible} visible rows"
    );
}

fn opening_a_linked_worktree_reveals_its_tip(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (index, commits) = indexed_fixture(240);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    if indexed {
        install_index(&mut state, index);
    }
    let tip = 180;
    let other = linked_tab(&mut state, commits[tip].id.as_ref());
    let id = other.id;
    state.repos.push(other);
    state.active_repo = Some(id);
    cx.update(|window, app| {
        window.focus(
            &view.read(app).sidebar_pane.read(app).sidebar_focus.clone(),
            app,
        );
    });
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "opened worktree graph", |cx| {
        if indexed {
            cx.update(|_, app| {
                history
                    .read(app)
                    .indexed
                    .presentation
                    .as_ref()
                    .is_some_and(|p| p.key.repo_id == id)
            })
        } else {
            shown_log_repo(cx, &view) == Some(id)
        }
    });
    crate::view::test_support::redraw(cx);
    cx.update(|window, app| {
        let history = history.read(app);
        assert_tip_visible(history, tip);
        assert!(history.history_panel_focus_handle.is_focused(window));
    });
    wait_until(cx, "worktree lane", |cx| {
        matches!(published_lane(cx, &view, id), LaneFocus::Lane(_))
    });
    assert_eq!(
        store.snapshot().repos[1].history_state.selected_commit,
        None
    );
}

#[gpui::test]
fn the_paged_log_opens_on_the_new_worktrees_tip(cx: &mut gpui::TestAppContext) {
    opening_a_linked_worktree_reveals_its_tip(cx, false);
}

#[gpui::test]
fn the_indexed_log_opens_on_the_new_worktrees_tip(cx: &mut gpui::TestAppContext) {
    opening_a_linked_worktree_reveals_its_tip(cx, true);
}

#[gpui::test]
fn a_new_worktree_waits_for_status_and_manual_scrolling_cancels_the_jump(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(200), None)));
    let push = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        draw_first_frame_of_tab(cx, &view, state);
    };
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let offset = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
        })
    };
    for manual in [false, true] {
        let mut other = linked_tab(&mut state, "c180");
        let id = other.id;
        let dirty = modified_status();
        other.status = Loadable::Loading;
        other.open = Loadable::Loading;
        state.repos.push(other);
        state.active_repo = Some(id);
        push(cx, &state);
        state.repos.last_mut().unwrap().open = Loadable::Ready(());
        push(cx, &state);
        wait_until(cx, "new worktree's log", |cx| {
            shown_log_repo(cx, &view) == Some(id)
        });
        assert_eq!(offset(cx), px(0.0), "the status is not known yet");
        if manual {
            let at = cx.update(|_, app| {
                history
                    .read(app)
                    .history_scroll
                    .0
                    .borrow()
                    .base_handle
                    .bounds()
                    .center()
            });
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-340.0))),
                ..Default::default()
            });
            crate::view::test_support::redraw(cx);
            assert!(offset(cx) < px(-10.0));
        }
        let before = offset(cx);
        let repo = state.repos.last_mut().unwrap();
        repo.status = dirty;
        repo.status_rev += 1;
        push(cx, &state);
        crate::view::test_support::redraw(cx);
        assert!(offset(cx) <= before);
        if !manual {
            assert_eq!(offset(cx), px(0.0));
            wait_until(cx, "uncommitted lane", |cx| {
                matches!(published_lane(cx, &view, id), LaneFocus::Lane(_))
            });
        }
        assert_eq!(
            history_primary_selection(state.repos.last().unwrap()),
            Some(HistoryPrimarySelection::WorkingTree)
        );
    }
}

#[gpui::test]
fn revealing_the_current_worktrees_changes_cancels_an_older_branch_jump(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(100), Some("c99"))));
    state.repos[0].status = modified_status();
    state.repos[0].status_rev += 1;
    let id = state.repos[0].id;
    let path = state.repos[0].spec.workdir.clone();
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|_, app| {
        history.update(app, |h, cx| {
            h.request_reveal_commit(id, CommitId("c180".into()), None, cx);
            assert!(h.pending_history_reveal.is_some());
            h.reveal_worktree(id, path, true, Some(CommitId("c0".into())), cx);
        });
    });
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    let mut next = (*store.snapshot()).clone();
    let log = &mut next.repos[0].history_state;
    log.log = Loadable::Ready(Arc::new(log_page(commits(200), None)));
    log.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(next.clone()));
    draw_first_frame_of_tab(cx, &view, &next);
    wait_until(cx, "delayed branch tip", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .is_some_and(|cache| cache.page.commits.len() == 200)
        })
    });
    crate::view::test_support::redraw(cx);
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    assert_eq!(
        history_primary_selection(&store.snapshot().repos[0]),
        Some(HistoryPrimarySelection::WorkingTree)
    );
    cx.update(|_, app| assert_eq!(history.read(app).history_scroll_position(), 0.0));
}

#[gpui::test]
fn revealing_a_clean_worktree_clears_a_history_focus_hiding_its_head(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet};
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(15), None)));
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![branch("main", "c40"), branch("other", "c0")]));
    repo.branches_rev += 1;
    repo.status = Loadable::Ready(Default::default());
    repo.status_rev += 1;
    repo.history_state.history_focus =
        HistoryFocusSet::from_iter([HistoryFocus::local_branch("other")]);
    repo.history_state.selected_commit = Some(CommitId("c0".into()));
    repo.history_state.selected_commit_rev += 1;
    repo.history_state.log_rev += 1;
    let id = repo.id;
    let path = repo.spec.workdir.clone();
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|_, app| {
        history.update(app, |h, cx| {
            h.reveal_worktree(id, path, true, Some(CommitId("c40".into())), cx);
        });
    });
    wait_until(
        cx,
        "history focus obstructing the requested commit clears",
        |_| {
            store.snapshot().repos[0]
                .history_state
                .history_focus
                .is_empty()
        },
    );
    let log = &mut state.repos[0].history_state;
    log.history_focus = Default::default();
    log.log = Loadable::Ready(Arc::new(log_page(commits(60), None)));
    log.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "the current worktree's tip", |cx| {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            .is_some_and(|id| id.as_ref() == "c40")
            && cx.update(|_, app| history.read(app).pending_history_reveal.is_none())
    });
    crate::view::test_support::redraw(cx);
    cx.update(|_, app| assert_tip_visible(history.read(app), 40));
}

#[gpui::test]
fn opening_a_worktree_waits_for_the_branch_tip_even_if_the_filtered_log_starts_empty(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(10), None)));
    let mut tab = linked_tab(&mut state, "c40");
    let id = tab.id;
    tab.history_state.history_scope = LogScope::MergesOnly;
    tab.history_state.log = Loadable::Ready(Arc::new(log_page(vec![], None)));
    tab.history_state.log_rev += 1;
    tab.branches = Loadable::Loading;
    state.repos.push(tab);
    state.active_repo = Some(id);
    let push = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        draw_first_frame_of_tab(cx, &view, state);
    };
    push(cx, &state);
    crate::view::test_support::redraw(cx);
    let repo = &mut state.repos[1];
    repo.branches = Loadable::Ready(Arc::new(vec![branch("older", "c40")]));
    repo.branches_rev += 1;
    push(cx, &state);
    wait_until(cx, "a scope showing the checked-out commit", |_| {
        store.snapshot().repos[1].history_state.history_scope == LogScope::FullReachable
    });
    let log = &mut state.repos[1].history_state;
    log.history_scope = LogScope::FullReachable;
    log.log = Loadable::Ready(Arc::new(log_page(commits(60), None)));
    log.log_rev += 1;
    push(cx, &state);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    wait_until(cx, "the current worktree's full log", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .is_some_and(|cache| cache.page.commits.len() == 60)
        })
    });
    crate::view::test_support::redraw(cx);
    cx.update(|_, app| assert_tip_visible(history.read(app), 40));
}

#[gpui::test]
fn the_previous_authors_first_commit_is_not_head_while_the_log_reloads(
    cx: &mut gpui::TestAppContext,
) {
    let page = Arc::new(log_page(commits(10), None));
    let (view, cx, mut state, store) = mount(cx, page.clone());
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("HEAD".into());
    repo.head_branch_rev += 1;
    repo.history_state.history_scope = LogScope::FirstParent;
    repo.history_state.log = Loadable::Loading;
    repo.history_state.retained_log_while_loading = Some(page.clone());
    repo.history_state.log_rev += 1;
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let draw = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        draw_first_frame_of_tab(cx, &view, state);
        wait_until(cx, "first-parent rows", |cx| {
            cx.update(|_, app| {
                history
                    .read(app)
                    .history_cache
                    .as_ref()
                    .is_some_and(|cache| {
                        cache.base.request.history_scope == LogScope::FirstParent
                            && cache.page.commits.len()
                                == if state.repos[0].history_state.log.is_loading() {
                                    10
                                } else {
                                    12
                                }
                    })
            })
        });
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .unwrap()
                .base
                .row_vms[0]
                .is_head
        })
    };
    assert!(!draw(cx, &state));
    let repo = &mut state.repos[0];
    repo.history_state.log = Loadable::Ready(Arc::new(log_page(commits(12), None)));
    repo.history_state.retained_log_while_loading = None;
    repo.history_state.log_rev += 1;
    assert!(draw(cx, &state));
}

#[gpui::test]
fn an_author_filtered_worktree_waits_for_the_branch_table_before_changing_scope(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(15), None)));
    let repo = &mut state.repos[0];
    repo.history_state.history_scope = LogScope::FirstParent;
    repo.history_state.history_author_filter = Some("author".to_string());
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Loading;
    repo.branches_rev += 1;
    repo.status = Loadable::Ready(Default::default());
    repo.status_rev += 1;
    let id = repo.id;
    let path = repo.spec.workdir.clone();
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "first parent graph", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .is_some_and(|p| p.base.request.history_scope == LogScope::FirstParent)
        })
    });
    cx.update(|_, app| {
        history.update(app, |h, cx| {
            h.reveal_worktree(id, path, true, Some(CommitId("c40".into())), cx);
        })
    });
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::FirstParent
    );
    cx.update(|_, app| assert!(history.read(app).pending_history_reveal.is_some()));
    state.repos[0].branches = Loadable::Ready(Arc::new(vec![branch("main", "c40")]));
    state.repos[0].branches_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "the author filter to clear once HEAD is known", |_| {
        store.snapshot().repos[0]
            .history_state
            .history_author_filter
            .is_none()
    });
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::FirstParent
    );
}

fn reveal_author_filtered_tip(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (index, commits) = indexed_fixture(64);
    let shown_tip = commits[3].id.clone();
    let hidden_tip = CommitId("ffff000000000000000000000000000000000000".into());
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    if indexed {
        install_index(&mut state, index);
    }
    let repo = &mut state.repos[0];
    repo.history_state.history_author_filter = Some("author".to_string());
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![branch("main", hidden_tip.as_ref())]));
    repo.branches_rev += 1;
    repo.status = Loadable::Ready(Default::default());
    repo.status_rev += 1;
    let id = repo.id;
    let path = repo.spec.workdir.clone();
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "author-filtered Git log", |cx| {
        cx.update(|_, app| {
            let h = history.read(app);
            if indexed {
                h.indexed
                    .presentation
                    .as_ref()
                    .is_some_and(|p| p.key.history_author_filter.is_some())
            } else {
                h.history_cache
                    .as_ref()
                    .is_some_and(|p| p.base.request.history_author_filter.is_some())
            }
        })
    });
    cx.update(|_, app| {
        history.update(app, |h, cx| {
            h.request_reveal_commit(id, shown_tip.clone(), Some(LogScope::AllBranches), cx);
        })
    });
    wait_until(cx, "a visible match", |_| {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&shown_tip)
    });
    assert!(
        store.snapshot().repos[0]
            .history_state
            .history_author_filter
            .is_some()
    );
    for tag in [false, true] {
        let missing = CommitId("eeee000000000000000000000000000000000000".into());
        cx.update(|_, app| {
            history.update(app, |h, cx| {
                if tag {
                    h.request_reveal_tag(id, missing, "orphan".into(), cx);
                } else {
                    h.request_reveal_commit(id, missing, Some(LogScope::AllBranches), cx);
                }
            });
        });
        store
            .barrier_for_test()
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        assert_eq!(
            store.snapshot().repos[0]
                .history_state
                .history_author_filter
                .as_deref(),
            Some("author"),
            "a missing reference must leave the filter alone"
        );
        cx.update(|_, app| assert!(history.read(app).pending_history_reveal.is_none()));
    }
    cx.update(|_, app| {
        history.update(app, |h, cx| {
            h.reveal_worktree(id, path, true, Some(hidden_tip.clone()), cx);
        })
    });
    wait_until(cx, "the author filter hiding HEAD to clear", |_| {
        store.snapshot().repos[0]
            .history_state
            .history_author_filter
            .is_none()
    });
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::AllBranches
    );
    let mut unfiltered = (*state.repos[0].history_state.log.ready().unwrap().as_ref()).clone();
    unfiltered
        .commits
        .push(commit(hidden_tip.as_ref(), &[], "older worktree"));
    let log = &mut state.repos[0].history_state;
    log.history_author_filter = None;
    log.indexed = Default::default();
    log.log_snapshot = None;
    log.log = Loadable::Ready(Arc::new(unfiltered));
    log.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "the previously hidden tip to come into view", |cx| {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&hidden_tip)
            && cx.update(|_, app| history.read(app).pending_history_reveal.is_none())
    });
    crate::view::test_support::redraw(cx);
    cx.update(|_, app| assert_tip_visible(history.read(app), 64));
}

#[gpui::test]
fn a_paged_worktree_jump_clears_only_the_author_filter_that_hides_its_tip(
    cx: &mut gpui::TestAppContext,
) {
    reveal_author_filtered_tip(cx, false);
}

#[gpui::test]
fn an_indexed_worktree_jump_clears_only_the_author_filter_that_hides_its_tip(
    cx: &mut gpui::TestAppContext,
) {
    reveal_author_filtered_tip(cx, true);
}

#[gpui::test]
fn an_opening_worktrees_pending_jump_yields_to_a_manual_selection(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(100), Some("c99"))));
    let other = linked_tab(&mut state, "c180");
    let id = other.id;
    state.repos.push(other);
    state.active_repo = Some(id);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "first page", |cx| shown_log_repo(cx, &view) == Some(id));
    let at = cx.update(|_, app| {
        let h = history.read(app);
        assert!(h.pending_history_reveal.is_some());
        h.history_viewport_bounds().unwrap().center()
    });
    cx.simulate_click(at, gpui::Modifiers::default());
    crate::view::test_support::redraw(cx);
    wait_until(cx, "selection", |_| {
        store.snapshot().repos[1]
            .history_state
            .selected_commit
            .is_some()
    });
    let repo = &mut state.repos[1];
    repo.history_state.selected_commit = store.snapshot().repos[1]
        .history_state
        .selected_commit
        .clone();
    repo.history_state.selected_commit_rev += 1;
    repo.history_state.log = Loadable::Ready(Arc::new(log_page(commits(200), None)));
    repo.history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "next page", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .is_some_and(|cache| cache.page.commits.len() == 200)
        })
    });
    crate::view::test_support::redraw(cx);
    cx.update(|_, app| {
        let h = history.read(app);
        assert!(h.pending_history_reveal.is_none());
        assert_eq!(h.history_scroll_position(), 0.0);
    });
}

#[gpui::test]
fn a_new_worktree_keeps_new_focus_and_follows_a_changed_tip_while_paging(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(100), Some("c99"))));
    let mut other = linked_tab(&mut state, "c180");
    let id = other.id;
    other.open = Loadable::Loading;
    state.repos.push(other);
    state.active_repo = Some(id);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let push = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        draw_first_frame_of_tab(cx, &view, state);
    };
    cx.update(|window, app| {
        window.focus(&history.read(app).history_panel_focus_handle.clone(), app)
    });
    push(cx, &state);
    let other_focus = cx.update(|window, app| {
        let focus = view.read(app).sidebar_pane.read(app).sidebar_focus.clone();
        window.focus(&focus, app);
        focus
    });
    state.repos[1].open = Loadable::Ready(());
    push(cx, &state);
    wait_until(cx, "opening tip", |cx| {
        cx.update(|_, app| history.read(app).pending_history_reveal.is_some())
    });
    cx.update(|window, _| assert!(other_focus.is_focused(window)));
    state.repos[1].branches = Loadable::Ready(Arc::new(vec![branch("older", "c70")]));
    state.repos[1].branches_rev += 1;
    push(cx, &state);
    wait_until(cx, "new tip on the first page", |cx| {
        cx.update(|_, app| history.read(app).pending_history_reveal.is_none())
    });
    cx.update(|window, app| {
        assert!(other_focus.is_focused(window));
        assert_tip_visible(history.read(app), 70);
    });
}

#[gpui::test]
fn opening_a_worktree_retires_the_previous_tabs_unfinished_reveal(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits(100), None)));
    let other = linked_tab(&mut state, "c80");
    let id = other.id;
    let previous = state.repos[0].id;
    let old_target = CommitId("unresolved".into());
    state.repos[0].history_state.reveal_target = Some(old_target.clone());
    state.repos.push(other);
    state.active_repo = Some(id);
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, _| {
            history.pending_history_reveal = Some(PendingHistoryReveal {
                repo_id: previous,
                commit_id: old_target,
                fallback_scope: None,
                target: HistoryRevealTarget::Commit,
                store_request: None,
            });
        })
    });
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    wait_until(cx, "retired old reveal", |_| {
        store.snapshot().repos[0]
            .history_state
            .reveal_target
            .is_none()
    });
}

#[gpui::test]
fn a_reveal_during_a_tab_switch_waits_for_the_destinations_index(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(250);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..100].to_vec(), None)));
    install_index(&mut state, index);
    let other = other_tab(&state);
    let path = other.spec.workdir.clone();
    state.repos.push(other);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    wait_until(cx, "the first tab's index", |cx| {
        cx.update(|_, app| history.read(app).indexed.presentation.is_some())
    });
    let target = commits[185].id.clone();
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_submodule_log(path, target.clone(), window, cx)
        });
    });
    wait_for_store(cx, &view, "the requested commit in the new tab", || {
        store.snapshot().repos[1]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&target)
    });
    wait_until(cx, "reveal settled", |cx| {
        cx.update(|_, app| history.read(app).pending_history_reveal.is_none())
    });
    cx.update(|_, app| assert_tip_visible(history.read(app), 185));
}

#[gpui::test]
fn indexed_tab_round_trip_reuses_the_presented_graph_without_a_bootstrap_frame(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    state.repos[0].head_branch = Loadable::Ready("older-tip".into());
    state.repos[0].head_branch_rev += 1;
    state.repos[0].branches = Loadable::Ready(Arc::new(vec![branch(
        "older-tip",
        commits[300].id.as_ref(),
    )]));
    state.repos[0].branches_rev += 1;
    install_index(&mut state, index);
    let mut other = state.repos[0].clone();
    other.id = RepoId(2);
    other.spec.workdir = PathBuf::from("/tmp/history-other-indexed-tab");
    other.head_branch = Loadable::Ready("newer-tip".into());
    other.head_branch_rev += 1;
    other.branches = Loadable::Ready(Arc::new(vec![branch(
        "newer-tip",
        commits[100].id.as_ref(),
    )]));
    other.branches_rev += 1;
    state.repos.push(other);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "first tab indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let (first, first_window, first_position) = cx.update(|_, app| {
        history.update(app, |history, _| {
            let mut scroll = history.scroll_interaction.borrow_mut();
            let logical = scroll.logical.as_mut().unwrap();
            logical.set_position(5.0 * logical.height + 7.0);
            (
                history.indexed.presentation.clone().unwrap(),
                history.indexed.window.clone().unwrap(),
                logical.position(),
            )
        })
    });
    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "second tab indexed viewport", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .indexed
                .presentation
                .as_ref()
                .is_some_and(|shown| shown.key.repo_id == RepoId(2))
        })
    });
    cx.update(|_, app| {
        history.update(app, |history, cx| {
            history.update_history_row_hover(
                Some((0, HistoryRowHoverArea::Author)),
                Some("other tab author".into()),
                cx,
            );
        });
    });
    state.active_repo = Some(RepoId(1));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|window, app| {
        history.update(app, |history, cx| {
            history.state = Arc::new(state);
            history.ensure_indexed_history(cx);
            history.apply_indexed_history(cx);
            let shown = history
                .indexed
                .presentation
                .as_ref()
                .expect("a warm tab must present its prepared graph on its first frame");
            assert!(Arc::ptr_eq(shown, &first));
            let refs = history.graph_refs.get(history.active_repo().unwrap());
            assert!(
                Arc::ptr_eq(&shown.key.graph_style, &refs.style),
                "a warm tab must avoid comparing every branch on each frame"
            );
            assert!(std::rc::Rc::ptr_eq(
                history.indexed.window.as_ref().unwrap(),
                &first_window,
            ));
            assert_eq!(
                history
                    .scroll_interaction
                    .borrow()
                    .logical
                    .as_ref()
                    .unwrap()
                    .position(),
                first_position,
            );
            assert!(!history.indexed_is_building());
            assert!(history.history_cache.is_none());
            assert!(history.row_hover.is_none());
            assert!(history.row_hover_tooltip.is_none());
        });
        window.refresh();
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("indexed_history_viewport").is_some());
}

/// The lane the sidebar fades `repo`'s badges beside.
fn published_lane(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    repo: RepoId,
) -> LaneFocus {
    cx.update(|_, app| {
        view.read(app)
            .ui_model
            .read(app)
            .selected_lanes
            .read(app)
            .for_repo(repo)
            .focus
    })
}

/// The repository whose log the history view has built.
fn shown_log_repo(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>) -> Option<RepoId> {
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        history
            .history_cache
            .as_ref()
            .map(|cache| cache.base.request.repo_id)
    })
}

/// Switches to `state`'s active tab and draws its first frame, before the
/// parked log rebuild can run.
fn draw_first_frame_of_tab(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    state: &AppState,
) {
    cx.update(|_, app| {
        let ui_model = view.read(app).ui_model.clone();
        ui_model.update(app, |model, cx| {
            model.set_state(Arc::new(state.clone()), cx)
        });
    });
    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });
}

/// A second tab on the three-commit `page`, with changes so the log draws
/// its uncommitted row even before the commits are built.
fn other_tab(state: &AppState) -> RepoState {
    let mut other = state.repos[0].clone();
    other.id = RepoId(2);
    other.spec.workdir = std::env::temp_dir().join("history-lane-other-tab");
    other.status = modified_status();
    other.status_rev += 1;
    other
}

fn modified_status() -> Loadable<Arc<RepoStatus>> {
    use gitcomet_core::domain::{FileStatus, FileStatusKind};
    Loadable::Ready(Arc::new(RepoStatus {
        unstaged: Arc::new(vec![FileStatus {
            path: PathBuf::from("changed.txt"),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]),
        ..Default::default()
    }))
}

fn three_commit_page() -> Arc<LogPage> {
    Arc::new(log_page(
        vec![
            commit("tip", &["mid"], "tip"),
            commit("mid", &["base"], "mid"),
            commit("base", &[], "base"),
        ],
        None,
    ))
}

fn selected_branch(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> Option<SharedString> {
    cx.update(|_, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, _| match history.history_lane_highlight() {
            HistoryLaneHighlight::Resolved(Some(selection)) => selection.branch,
            _ => None,
        })
    })
}

#[gpui::test]
fn a_clean_checkout_highlights_the_selected_row_while_the_graph_rebuilds(
    cx: &mut gpui::TestAppContext,
) {
    let (_, commits) = indexed_fixture_with_width(8, 2, false);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main", commits[0].id.as_ref()),
        branch("topic", commits[1].id.as_ref()),
    ]));
    repo.branches_rev += 1;
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    assert_eq!(selected_branch(cx, &view).as_deref(), Some("main"));
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("topic".into());
    repo.head_branch_rev += 1;
    assert_eq!(
        history_primary_selection(repo),
        Some(HistoryPrimarySelection::Commit(commits[1].id.clone()))
    );
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    hold_rebuild(cx, &view, &state);
    assert_eq!(
        selected_branch(cx, &view).as_deref(),
        Some("topic"),
        "the row renderer already selects the new HEAD"
    );
    release_rebuild(cx, &view);
    assert_eq!(selected_branch(cx, &view).as_deref(), Some("topic"));

    // While switching back, the old graph still reserves column zero for
    // topic. An explicit selection there must keep the displayed owner.
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.history_state.selected_commit = Some(commits[3].id.clone());
    hold_rebuild(cx, &view, &state);
    assert_eq!(
        selected_branch(cx, &view).as_deref(),
        Some("topic"),
        "old reservation"
    );
    release_rebuild(cx, &view);
    assert_eq!(selected_branch(cx, &view).as_deref(), Some("topic"));
}

fn for_both_graphs(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    mut state: AppState,
    store: &AppStore,
    index: gitcomet_core::history_index::HistoryIndexHandle,
    check: impl Fn(&mut gpui::VisualTestContext),
) {
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    ensure_history_cache_for_tests(cx, view, Arc::new(state.clone()));
    check(cx);
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, view, Arc::new(state));
    wait_until(cx, "first indexed window", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history.indexed.window.is_some()
        })
    });
    check(cx);
}

#[gpui::test]
fn a_shared_merge_parent_uses_the_node_owner_after_the_reserved_lane_ends(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture_with_parents(4, |row| match row {
        0 => smallvec::SmallVec::from([2, 1]),
        1 | 2 => smallvec::SmallVec::from([3]),
        _ => smallvec::SmallVec::new(),
    });
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("topic".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("dev", commits[0].id.as_ref()),
        branch("main", commits[1].id.as_ref()),
        branch("topic", commits[1].id.as_ref()),
    ]));
    repo.branches_rev += 1;
    let main = lane_colors::BranchLaneColors::for_repo(repo).branch("main");
    for_both_graphs(cx, &view, state, &store, index, |cx| {
        let selection = cx.update(|_, app| {
            view.read(app)
                .ui_model
                .read(app)
                .selected_lanes
                .read(app)
                .for_repo(RepoId(1))
        });
        assert_eq!(selection.focus, LaneFocus::Lane(main));
        assert_eq!(
            selection.branch_tone("main", main),
            lane_colors::LaneTone::Full,
            "wrong owner {:?}",
            selection.branch
        );
    });
}

#[gpui::test]
fn selecting_a_remote_hidden_in_the_log_uses_the_visible_commit_colour(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(410);
    let tip = commits[3].id.clone();
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    let repo = &mut state.repos[0];
    repo.branches = Loadable::Ready(Arc::new(vec![branch("main", commits[0].id.as_ref())]));
    repo.branches_rev += 1;
    repo.remote_branches = Loadable::Ready(Arc::new(vec![remote_branch(
        "origin",
        "topic",
        tip.as_ref(),
    )]));
    repo.remote_branches_rev += 1;
    repo.history_state.selected_commit = Some(tip.clone());
    crate::view::test_support::hide_remotes_in_history(repo, &["origin"]);
    let colors = lane_colors::BranchLaneColors::for_repo(repo);
    let id = repo.id;
    for_both_graphs(cx, &view, state, &store, index, |cx| {
        let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
        for highlight in [true, false] {
            cx.update(|_, app| {
                history.update(app, |view, cx| {
                    view.history_highlight_commit_chain = highlight;
                    view.publish_lane_focus(cx);
                })
            });
            cx.update(|_, app| {
                let theme = AppTheme::current(app);
                let view = history.read(app);
                let base = &view.displayed_cache(id).unwrap().base;
                let node = base.commit_lanes.node(&tip).unwrap();
                assert_ne!(colors.branch("topic"), node.color);
                let selection = view.selected_lanes.read(app).for_repo(id);
                assert_eq!(
                    selection.branch_icon_color(theme, &colors, "topic", Some(&tip)),
                    history_graph::lane_color(theme, node.color),
                    "chain highlighting {highlight}"
                );
            });
        }
    });
}

#[gpui::test]
fn the_first_visible_branch_owns_its_lane_when_head_is_filtered_out(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(500);
    let tip = commits[0].id.clone();
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main", "outside"),
        branch("topic", tip.as_ref()),
    ]));
    repo.branches_rev += 1;
    repo.history_state.selected_commit = Some(tip);
    for_both_graphs(cx, &view, state, &store, index, |cx| {
        assert_eq!(selected_branch(cx, &view).as_deref(), Some("topic"));
    });
}

#[gpui::test]
fn a_decoration_only_rename_updates_the_selected_lane_owner(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    let repo = &mut state.repos[0];
    repo.history_state.history_scope = LogScope::CurrentBranch;
    repo.history_state.selected_commit = Some(CommitId("mid".into()));
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    let slot = lane_colors::preferred_color(b"alpha");
    let renamed = (0..10000)
        .map(|i| format!("alias-{i}"))
        .find(|name| lane_colors::preferred_color(name.as_bytes()) == slot)
        .unwrap();
    let mut previous = None;
    for name in ["alpha", renamed.as_str()] {
        state.repos[0].branches =
            Loadable::Ready(Arc::new(vec![branch("main", "tip"), branch(name, "mid")]));
        state.repos[0].branches_rev += 1;
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
        let rows = cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            let cache = history.history_cache.as_ref().unwrap();
            assert_eq!(
                cache.decorations.request.branches_rev,
                state.repos[0].branches_rev
            );
            cache.base.graph_rows.clone()
        });
        if let Some(old) = previous.replace(rows.clone()) {
            assert!(Arc::ptr_eq(&old, &rows), "only the decoration changed");
        }
        assert_eq!(selected_branch(cx, &view).as_deref(), Some(name));
    }
}

#[test]
fn the_sidebar_uses_the_graphs_owner_when_head_shares_a_tip() {
    use crate::view::rows::history_graph_paint::selected_lane_at;

    let branches = [branch("feature", "tip"), branch("main", "tip")];
    let colors = lane_colors::BranchLaneColors::new(&branches, &[]);
    let tips = colors.tip_colors(&branches, &[]);
    let commits = three_commit_page();
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits.commits,
        ["tip"],
        Some("tip"),
        &[],
        &tips,
    );
    let (_, head_items) =
        build_history_branch_ref_items_by_target(&branches, &[], Some("feature"), Some("tip"));
    let head_row = HistoryDecorationRowVm {
        ref_items: head_items.unwrap(),
        branches_text: Default::default(),
        branch_chips: Arc::from([]),
        tag_names: Arc::from([]),
        lane_branch: None,
    };
    let lane = selected_lane_at(&rows, &routes, 1, None);
    let selected = history_lane_selection(lane, None, |ix| (ix == 0).then_some(&head_row)).unwrap();
    assert_eq!(selected.lane.color_ix, colors.branch("main"));
    assert_eq!(selected.branch.as_deref(), Some("main"));
}

#[gpui::test]
fn sidebar_tracks_the_owner_of_a_selected_lane_even_when_colors_collide(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::{BranchLaneColors, LaneTone};
    use gitcomet_ui_kit::theme::GRAPH_LANE_PALETTE_SIZE;
    let mut branches = (0..=GRAPH_LANE_PALETTE_SIZE)
        .map(|ix| branch(&format!("feature-{ix:02}"), "off-page"))
        .collect::<Vec<_>>();
    let colors = BranchLaneColors::new(&branches, &[]);
    let last = branches.len() - 1;
    let other = branches[..last]
        .iter()
        .position(|branch| colors.local(&branch.name) == colors.local(&branches[last].name))
        .unwrap();
    branches[last].target = CommitId("curves".into());
    branches[other].target = CommitId("merge".into());
    let curved = branches[last].name.clone();
    let flow = branches[other].name.clone();
    branches.push(branch("dev", "main"));
    let page = Arc::new(log_page(
        vec![
            commit("merge", &["flow-parent", "main"], "merge"),
            commit("curves", &["edge-fix"], "curves"),
            commit("edge-fix", &["base"], "edge fix"),
            commit("main", &["base"], "main"),
            commit("flow-parent", &["base"], "flow parent"),
            commit("base", &[], "base"),
        ],
        None,
    ));
    let (view, cx, mut state, store) = mount(cx, page);
    state.repos[0].head_branch = Loadable::Ready("dev".into());
    state.repos[0].head_branch_rev += 1;
    state.repos[0].branches = Loadable::Ready(Arc::new(branches));
    state.repos[0].branches_rev += 1;
    for (anchor, owner, other) in [
        ("curves", &curved, &flow),
        ("merge", &flow, &curved),
        ("edge-fix", &curved, &flow),
    ] {
        state.repos[0].history_state.selected_commit = Some(CommitId(anchor.into()));
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
        wait_until(cx, "selected branch badge", |cx| {
            let selection = cx.update(|_, app| {
                view.read(app)
                    .ui_model
                    .read(app)
                    .selected_lanes
                    .read(app)
                    .for_repo(RepoId(1))
            });
            selection.branch_tone(owner, colors.branch(owner)) == LaneTone::Full
                && selection.branch_tone(other, colors.branch(other)) == LaneTone::Washed
        });
    }
}

/// The sidebar fades its badges by the lane the log publishes. A tab's log
/// rebuilds after a switch; publishing "no lane" meanwhile drew the badges at
/// full colour for a frame before they washed out again.
#[gpui::test]
fn returning_to_a_tab_keeps_its_published_lane_while_its_log_rebuilds(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    let mut other = other_tab(&state);
    other.history_state.selected_commit = Some(CommitId("mid".into()));
    state.repos.push(other);

    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "second tab's lane", |cx| {
        matches!(published_lane(cx, &view, RepoId(2)), LaneFocus::Lane(_))
    });
    let lane = published_lane(cx, &view, RepoId(2));

    state.active_repo = Some(RepoId(1));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "first tab's log", |cx| {
        shown_log_repo(cx, &view) == Some(RepoId(1))
    });

    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    assert_ne!(
        shown_log_repo(cx, &view),
        Some(RepoId(2)),
        "the log is still rebuilding"
    );
    assert_eq!(
        published_lane(cx, &view, RepoId(2)),
        lane,
        "the rebuild frame keeps the tab's lane"
    );

    wait_until(cx, "second tab's log", |cx| {
        shown_log_repo(cx, &view) == Some(RepoId(2))
    });
    assert_eq!(published_lane(cx, &view, RepoId(2)), lane);
}

#[gpui::test]
fn a_first_opened_tab_fades_badges_against_head_before_its_log_is_built(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    let mut other = other_tab(&state);
    other.head_branch = Loadable::Ready("main".into());
    other.head_branch_rev += 1;
    other.branches = Loadable::Ready(Arc::new(vec![branch("main", "tip")]));
    other.branches_rev += 1;
    let main = lane_colors::BranchLaneColors::for_repo(&other)
        .local("main")
        .unwrap();
    state.repos.push(other);

    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    assert_ne!(
        shown_log_repo(cx, &view),
        Some(RepoId(2)),
        "the log is not built yet"
    );
    assert_eq!(published_lane(cx, &view, RepoId(2)), LaneFocus::Lane(main));

    wait_until(cx, "second tab's log", |cx| {
        shown_log_repo(cx, &view) == Some(RepoId(2))
    });
    assert_eq!(
        published_lane(cx, &view, RepoId(2)),
        LaneFocus::Lane(main),
        "the built log highlights the lane that was guessed"
    );
}

/// A first-opened tab whose selection is not HEAD has no lane to guess. Every
/// badge washes until the log says which lane to brighten, rather than all of
/// them showing at full colour and then all but one dimming.
#[gpui::test]
fn a_first_opened_tab_off_head_washes_every_badge_until_its_log_says(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    let mut other = other_tab(&state);
    other.head_branch = Loadable::Ready("main".into());
    other.head_branch_rev += 1;
    other.branches = Loadable::Ready(Arc::new(vec![branch("main", "tip")]));
    other.branches_rev += 1;
    other.history_state.selected_commit = Some(CommitId("mid".into()));
    state.repos.push(other);

    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    assert_ne!(
        shown_log_repo(cx, &view),
        Some(RepoId(2)),
        "the log is not built yet"
    );
    assert_eq!(published_lane(cx, &view, RepoId(2)), LaneFocus::Unknown);

    wait_until(cx, "second tab's lane", |cx| {
        matches!(published_lane(cx, &view, RepoId(2)), LaneFocus::Lane(_))
    });
}

/// A first-opened, clean tab on `main` whose HEAD the branch list does not
/// name yet, so its lane is `Unknown` until the log settles it.
fn clean_unguessable_tab(state: &AppState, log: Loadable<Arc<LogPage>>) -> RepoState {
    let mut other = other_tab(state);
    other.status = Loadable::Ready(Arc::new(RepoStatus::default()));
    other.status_rev += 1;
    other.head_branch = Loadable::Ready("main".into());
    other.head_branch_rev += 1;
    other.history_state.log = log;
    other.history_state.log_rev += 1;
    other
}

/// A pending log washes the badges. Once an empty page arrives, the first
/// frame can restore them without waiting for the background graph.
#[gpui::test]
fn a_first_opened_tab_with_an_empty_log_settles_its_washed_badges(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    state
        .repos
        .push(clean_unguessable_tab(&state, Loadable::Loading));
    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    assert_eq!(published_lane(cx, &view, RepoId(2)), LaneFocus::Unknown);

    state.repos[1].history_state.log = Loadable::Ready(Arc::new(log_page(Vec::new(), None)));
    state.repos[1].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    assert_eq!(published_lane(cx, &view, RepoId(2)), LaneFocus::Nothing);
}

/// A log that failed to load will not say which lane it highlights, so the
/// tab's badges return to full colour instead of staying washed.
#[gpui::test]
fn a_first_opened_tab_whose_log_failed_settles_its_washed_badges(cx: &mut gpui::TestAppContext) {
    let (view, cx, mut state, store) = mount(cx, three_commit_page());
    let failed = Loadable::Error("log failed".into());
    state.repos.push(clean_unguessable_tab(&state, failed));
    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);

    wait_until(cx, "the failed log settles the tab", |cx| {
        published_lane(cx, &view, RepoId(2)) == LaneFocus::Nothing
    });
}

#[gpui::test]
fn indexed_tab_with_a_ready_index_does_not_build_an_incomplete_bootstrap_graph(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, _) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    state.repos[0].id = RepoId(2);
    state.repos[0].head_branch = Loadable::Ready("older-tip".into());
    state.repos[0].branches = Loadable::Ready(Arc::new(vec![branch(
        "older-tip",
        commits[300].id.as_ref(),
    )]));
    state.active_repo = Some(RepoId(2));
    cx.update(|window, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, cx| {
            history.state = Arc::new(state);
            let _ = history.render(window, cx);
            assert!(history.indexed_is_building());
            assert!(history.history_cache.is_none());
            assert!(history.history_cache_inflight.is_none());
        });
    });
}

#[gpui::test]
fn leaving_a_cold_indexed_tab_does_not_block_the_next_tabs_bootstrap(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, _) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    let mut other = state.repos[0].clone();
    other.id = RepoId(2);
    other.spec.workdir = PathBuf::from("/tmp/history-fresh-paged-tab");
    state.repos.push(other);
    install_index(&mut state, index);
    cx.update(|window, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, cx| {
            history.state = Arc::new(state.clone());
            history.ensure_indexed_history(cx);
            assert!(history.indexed_is_building());
            state.active_repo = Some(RepoId(2));
            history.state = Arc::new(state);
            let _ = history.render(window, cx);
            assert!(!history.indexed_is_building());
            assert!(
                history
                    .history_cache_inflight
                    .as_ref()
                    .is_some_and(|request| { request.base_request.repo_id == RepoId(2) })
            );
            assert!(history.retained_indexed_tabs.is_empty());
        });
    });
}

#[gpui::test]
fn changing_a_cold_indexed_query_does_not_block_its_new_bootstrap(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, _) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    cx.update(|window, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, cx| {
            history.state = Arc::new(state.clone());
            history.ensure_indexed_history(cx);
            assert!(history.indexed_is_building());
        });
        state.repos[0].history_state.log_snapshot = None;
        state.repos[0].history_state.history_scope = LogScope::CurrentBranch;
        let state = Arc::new(state);
        view.read(app).ui_model.clone().update(app, |model, cx| {
            model.set_state(Arc::clone(&state), cx);
        });
        history.update(app, |history, _| history.state = state);
        window.refresh();
        let _ = window.draw(app);
        let history = history.read(app);
        assert!(!history.indexed_is_building());
        assert!(
            history
                .history_cache_inflight
                .as_ref()
                .is_some_and(|request| {
                    request.base_request.history_scope == LogScope::CurrentBranch
                })
        );
    });
    cx.run_until_parked();
}

#[gpui::test]
fn indexed_tab_retention_rejects_changed_refs_and_releases_closed_tabs(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    let mut other = state.repos[0].clone();
    other.id = RepoId(2);
    other.spec.workdir = PathBuf::from("/tmp/history-tab-invalidation");
    state.repos.push(other);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    for id in [RepoId(1), RepoId(2)] {
        state.active_repo = Some(id);
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
        wait_until(cx, "prepared indexed tab", |cx| {
            cx.update(|_, app| {
                history
                    .read(app)
                    .indexed
                    .presentation
                    .as_ref()
                    .is_some_and(|shown| shown.key.repo_id == id)
            })
        });
    }
    state.repos[0].branches =
        Loadable::Ready(Arc::new(vec![branch("new-tip", commits[100].id.as_ref())]));
    state.repos[0].branches_rev += 1;
    state.active_repo = Some(RepoId(1));
    cx.update(|_, app| {
        history.update(app, |history, cx| {
            history.state = Arc::new(state.clone());
            history.ensure_indexed_history(cx);
            assert!(history.indexed.presentation.is_none());
            assert!(history.indexed_is_building());
            assert!(history.retained_indexed_tabs.contains_key(&RepoId(2)));
            state.repos.retain(|repo| repo.id != RepoId(2));
            history.state = Arc::new(state);
            history.ensure_indexed_history(cx);
            assert!(history.retained_indexed_tabs.is_empty());
        });
    });
}

#[gpui::test]
fn releasing_an_inactive_index_drops_its_retained_ui_graph(cx: &mut gpui::TestAppContext) {
    assert_releasing_the_inactive_tab_drops_its_graph(cx, |state| {
        state.repos[0].history_state.indexed.reset_query();
    });
}

#[gpui::test]
fn parking_an_inactive_tab_drops_its_retained_ui_graph(cx: &mut gpui::TestAppContext) {
    assert_releasing_the_inactive_tab_drops_its_graph(cx, |state| {
        state.repos[0].set_backend_parked_for_test(true);
    });
}

fn assert_releasing_the_inactive_tab_drops_its_graph(
    cx: &mut gpui::TestAppContext,
    release: impl FnOnce(&mut AppState),
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    let mut other = state.repos[0].clone();
    other.id = RepoId(2);
    other.spec.workdir = PathBuf::from("/tmp/history-warm-tab");
    state.repos.push(other);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let mut graph = None;
    for id in [RepoId(1), RepoId(2)] {
        state.active_repo = Some(id);
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
        wait_until(cx, "prepared indexed tab", |cx| {
            cx.update(|_, app| {
                history
                    .read(app)
                    .indexed
                    .presentation
                    .as_ref()
                    .is_some_and(|shown| shown.key.repo_id == id)
            })
        });
        if graph.is_none() {
            graph = Some(cx.update(|_, app| {
                Arc::downgrade(
                    &history
                        .read(app)
                        .indexed
                        .presentation
                        .as_ref()
                        .unwrap()
                        .graph,
                )
            }));
        }
    }
    let graph = graph.unwrap();
    cx.update(|_, app| {
        assert!(
            history
                .read(app)
                .retained_indexed_tabs
                .contains_key(&RepoId(1))
        );
    });
    release(&mut state);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|_, app| {
        view.read(app).ui_model.clone().update(app, |model, cx| {
            model.set_state(Arc::new(state), cx);
        });
    });
    cx.update(|_, app| {
        history.read_with(app, |history, _| {
            assert!(history.retained_indexed_tabs.is_empty());
            assert!(
                graph.upgrade().is_none(),
                "UI retention must release the cold tab's topology"
            );
        });
    });
}

#[gpui::test]
fn indexed_displayed_rows_remain_selectable_during_range_handoff(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    // The store has to know which index is shown before it is replaced.
    crate::view::test_support::drain_store_worker(&view, cx);

    // The replacement supplies ranges while the existing presentation is still visible.
    let mut state = (*store.snapshot()).clone();
    let (replacement, _) = indexed_fixture(510);
    install_index(&mut state, replacement.clone());
    state.repos[0].history_state.indexed.range_index = Some(replacement);
    store.replace_snapshot_for_test(Arc::new(state));
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(Arc::ptr_eq(
            &history
                .indexed
                .presentation
                .as_ref()
                .unwrap()
                .graph
                .projection
                .index,
            &index
        ));
        assert!(history.select_indexed_commit(
            RepoId(1),
            commits[40].id.clone(),
            gitcomet_state::msg::CommitSelectMode::Single
        ));
    });
    wait_until(cx, "selection against the displayed index", |_| {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&commits[40].id)
    });
}

#[gpui::test]
fn indexed_unanchored_worktree_arrow_preserves_selection_and_viewport(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(500);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });

    let path = PathBuf::from("/tmp/filtered-worktree");
    for scan in [
        Loadable::Loading,
        Loadable::Ready(Arc::new(vec![dirty(
            path.to_str().unwrap(),
            "excluded-head",
        )])),
    ] {
        state.repos[0].history_state.worktree_selection = Some(path.clone());
        state.repos[0].worktree_dirty = scan;
        state.repos[0].worktree_dirty_rev += 1;
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        cx.update(|_, app| {
            let entity = view.read(app).main_pane.read(app).history_view.clone();
            entity.update(app, |history, cx| {
                history.state = Arc::new(state.clone());
                history.sync_indexed_plan(cx);
                let before = {
                    let mut scroll = history.scroll_interaction.borrow_mut();
                    let logical = scroll.logical.as_mut().unwrap();
                    logical.set_position(40.0 * logical.height + 7.0);
                    logical.position()
                };
                for direction in [-1, 1] {
                    assert!(
                        !history.history_select_adjacent_commit(direction, cx),
                        "no visible worktree row to step from"
                    );
                    assert!(!history.history_select_page(direction, cx));
                    assert_eq!(
                        history
                            .scroll_interaction
                            .borrow()
                            .logical
                            .as_ref()
                            .unwrap()
                            .position(),
                        before
                    );
                }
            });
        });
        cx.run_until_parked();
        assert_eq!(
            store.snapshot().repos[0].history_state.worktree_selection,
            Some(path.clone())
        );
    }
}

#[gpui::test]
fn indexed_stash_label_preserves_listed_message_and_summary_fallback(
    cx: &mut gpui::TestAppContext,
) {
    let (index, mut commits) = indexed_fixture(10);
    commits[0].summary = "On main: embedded message".into();
    commits[1].summary = "On main: fallback message".into();
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    state.repos[0].stashes = Loadable::Ready(Arc::new(vec![
        StashEntry {
            index: 0,
            id: commits[0].id.clone(),
            message: "display-message".into(),
            created_at: None,
        },
        StashEntry {
            index: 1,
            id: commits[1].id.clone(),
            message: "  ".into(),
            created_at: None,
        },
    ]));
    state.repos[0].stashes_rev += 1;
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let rows = &history.indexed.window.as_ref().unwrap().cache.base.row_vms;
        assert!(rows[0].is_stash && rows[1].is_stash);
        assert_eq!(rows[0].summary.as_ref(), "display-message");
        assert_eq!(rows[1].summary.as_ref(), "fallback message");
    });
}

#[gpui::test]
fn indexed_history_stays_at_the_top_only_when_the_first_row_is_aligned(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(100);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    install_index(&mut state, index);
    refresh_indexed(cx, &view, &store, &state, 100);

    install_index(&mut state, indexed_fixture(103).0);
    assert_eq!(
        refresh_indexed(cx, &view, &store, &state, 103),
        (0, 0.0, 103)
    );

    let check_changes = |cx: &mut gpui::VisualTestContext, state: &mut AppState, row, within| {
        state.repos[0].status = modified_status();
        state.repos[0].status_rev += 1;
        assert_eq!(
            refresh_indexed(cx, &view, &store, state, 104),
            (row, within, 104)
        );
        if row == 0 {
            assert!(
                cx.debug_bounds("history_working_tree_summary_row")
                    .is_some()
            );
        }
        state.repos[0].status = Loadable::Ready(Arc::default());
        state.repos[0].status_rev += 1;
        assert_eq!(
            refresh_indexed(cx, &view, &store, state, 103),
            (0, within, 103)
        );
    };
    check_changes(cx, &mut state, 0, 0.0);

    let bounds = cx.debug_bounds("indexed_history_viewport").unwrap();
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: bounds.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-0.25))),
        ..Default::default()
    });
    assert_eq!(logical_top(cx, &view), (0, 0.25, 103));
    check_changes(cx, &mut state, 1, 0.25);
    let before = top(cx, &view);
    install_index(&mut state, indexed_fixture(106).0);
    refresh_indexed(cx, &view, &store, &state, 106);
    assert_eq!(top(cx, &view), before);
}

#[gpui::test]
fn commits_arriving_at_the_top_are_drawn_when_their_index_publishes(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(100);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    install_index(&mut state, index);
    refresh_indexed(cx, &view, &store, &state, 100);

    // The store reloads the first page before it builds that page's index.
    // This backend never answers a range read, so only the page has the text.
    let (index, commits) = indexed_fixture(103);
    state.repos[0].history_state.log = Loadable::Ready(Arc::new(log_page(commits, None)));
    state.repos[0].history_state.log_rev += 1;
    install_index(&mut state, index);
    assert_eq!(
        refresh_indexed(cx, &view, &store, &state, 103),
        (0, 0.0, 103)
    );
    let drawn = [
        "history_row_0",
        "history_row_1",
        "history_row_2",
        "history_row_3",
    ]
    .map(|row| cx.debug_bounds(row).is_some());
    assert_eq!(drawn, [true; 4], "three new commits and the old tip");
}

#[gpui::test]
fn indexed_history_real_wheel_and_thumb_keep_position_during_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: None,
        }),
    );
    install_index(&mut state, index.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    let bounds = cx.debug_bounds("indexed_history_viewport").unwrap();
    cx.update(|_, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, _| {
            history.pending_history_reveal = Some(PendingHistoryReveal {
                repo_id: RepoId(1),
                commit_id: index.commit_id(0).unwrap(),
                fallback_scope: None,
                target: HistoryRevealTarget::Commit,
                store_request: None,
            })
        });
    });
    for _ in 0..25 {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: bounds.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-2000.25))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    let after_wheel = logical_top(cx, &view);
    assert!(after_wheel.0 > 1000);
    assert_eq!(after_wheel.2, 5000);
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .pending_history_reveal
                .is_none()
        )
    });
    // A late block response hydrates the current viewport without touching it.
    let block = after_wheel.0 / 256 * 256;
    state.repos[0].history_state.indexed.range_index = Some(index.clone());
    state.repos[0].history_state.indexed.ranges.insert(
        block,
        Arc::new(gitcomet_core::history_index::HistoryRange {
            body_previews: None,
            snapshot: index.snapshot.clone(),
            start: block,
            commits: commits[block..(block + 256).min(commits.len())].to_vec(),
        }),
    );
    state.repos[0].history_state.indexed.rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    cx.run_until_parked();
    assert_eq!(logical_top(cx, &view), after_wheel);

    // Drag the actual thumb using the production f64 logical metrics.
    let track = f32::from(bounds.size.height) - 8.0;
    let height = cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let scroll = history.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref().unwrap();
        (logical.position() / logical.max()) as f32
    });
    let thumb = point(
        bounds.right() - px(8.0),
        bounds.top() + px(4.0 + (track - 24.0) * height + 12.0),
    );
    cx.simulate_mouse_down(thumb, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_move(
        point(thumb.x, bounds.bottom() - px(40.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    let during = logical_top(cx, &view);
    assert!(during.0 > after_wheel.0);
    let (next, _) = indexed_fixture(5010);
    install_index(&mut state, next);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    // Let the background graph complete while the mouse remains down.
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    assert_eq!(
        logical_top(cx, &view),
        during,
        "refresh must not resize a dragged history"
    );
    cx.simulate_mouse_up(
        point(thumb.x, bounds.bottom() - px(40.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    wait_until(cx, "new indexed snapshot", |cx| {
        logical_top(cx, &view).2 == 5010
    });
    let after = logical_top(cx, &view);
    assert_eq!(after.0, during.0 + 10, "the same commit remains at the top");
    assert!((after.1 - during.1).abs() < 0.001);

    // With no explicit selection, arrows start at HEAD even when another
    // branch has thousands of newer commits above it.
    let head = state.repos[0]
        .history_state
        .indexed
        .index
        .as_ref()
        .unwrap()
        .commit_id(4000)
        .unwrap();
    state.repos[0].head_branch = Loadable::Ready("main".to_owned());
    state.repos[0].head_branch_rev += 1;
    state.repos[0].branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "main".to_owned(),
        target: head.clone(),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    state.repos[0].branches_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "HEAD attribution", |cx| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .indexed
                .presentation
                .as_ref()
                .is_some_and(|shown| shown.head.as_deref() == Some(head.as_ref()))
        })
    });
    cx.update(|window, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        let focus = entity.read(app).history_panel_focus_handle.clone();
        window.focus(&focus, app);
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert_eq!(history.indexed_position().unwrap().current, Some(4001));
        let scroll = history.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref().unwrap();
        let center = logical.position() + logical.viewport / 2.0;
        assert!((center - 4001.5 * logical.height).abs() < 0.01);
    });
}

#[gpui::test]
fn uncommitted_changes_at_index_publication_preserve_the_scrolled_page(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(100);
    let (view, cx, state, store) = mount(cx, Arc::new(log_page(commits, None)));
    scroll(cx, &view, Some(40));
    let before = top(cx, &view);
    publish_index_with(cx, &view, &store, state, index, |repo| {
        repo.status = modified_status();
        repo.status_rev += 1;
    });
    assert_eq!(logical_top(cx, &view), (41, 7.0, 101));
    assert_eq!(top(cx, &view), before);
}

#[gpui::test]
fn a_worktree_row_cleared_at_index_publication_leaves_the_rows_below_in_place(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(100);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    let head = commits[50].id.as_ref();
    set_dirty_worktrees(&mut state.repos[0], &[("upper", head), ("lower", head)]);
    let snapshot = Arc::new(state.clone());
    store.replace_snapshot_for_test(snapshot.clone());
    set_history_view_state_for_tests(cx, &view, snapshot);
    scroll(cx, &view, Some(50));
    publish_index_with(cx, &view, &store, state, index, |repo| {
        set_dirty_worktrees(repo, &[("lower", head)]);
    });
    // Commit 49 fills the gap above the lower row.
    assert_eq!(logical_top(cx, &view), (49, 7.0, 101));
}

#[gpui::test]
fn an_index_published_behind_a_diff_keeps_the_last_drawn_commit_in_place(
    cx: &mut gpui::TestAppContext,
) {
    let (_, commits) = indexed_fixture(100);
    let target = DiffTarget::commit(commits[45].id.clone(), PathBuf::from("a.rs"));
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    scroll(cx, &view, Some(40));
    let before = top(cx, &view);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());

    state.repos[0].diff_state.diff_target = Some(target);
    state.repos[0].diff_state.diff_state_rev += 1;
    refresh_behind_a_diff(cx, &view, &store, &state);

    // The new page reaches the hidden list first, and its index only later.
    let (index, commits) = indexed_fixture(103);
    let page = Arc::new(log_page(commits, None));
    state.repos[0].history_state.log = Loadable::Ready(Arc::clone(&page));
    state.repos[0].history_state.log_rev += 1;
    refresh_behind_a_diff(cx, &view, &store, &state);
    wait_until(cx, "the hidden list takes the new page", |cx| {
        cx.update(|_, app| {
            let cache = history.read(app).history_cache.as_ref();
            cache.is_some_and(|cache| Arc::ptr_eq(&cache.page, &page))
        })
    });
    install_index(&mut state, index);
    refresh_behind_a_diff(cx, &view, &store, &state);
    wait_until(cx, "the hidden list takes the index", |cx| {
        cx.update(|_, app| history.read(app).indexed.presentation.is_some())
    });

    state.repos[0].diff_state.diff_target = None;
    state.repos[0].diff_state.diff_state_rev += 1;
    refresh_indexed(cx, &view, &store, &state, 103);
    assert_eq!(top(cx, &view), before);
}

#[gpui::test]
fn a_tab_indexed_behind_its_diff_opens_at_the_top(cx: &mut gpui::TestAppContext) {
    let (_, commits) = indexed_fixture(100);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    scroll(cx, &view, Some(40));
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());

    // The next tab shares the first one's commits, and its diff hides History.
    let (index, commits) = indexed_fixture(103);
    let mut next = state.repos[0].clone();
    next.id = RepoId(2);
    next.spec.workdir = PathBuf::from("/tmp/history-refresh-next-tab");
    next.diff_state.diff_target = Some(DiffTarget::commit(
        commits[45].id.clone(),
        PathBuf::from("a.rs"),
    ));
    next.diff_state.diff_state_rev += 1;
    next.history_state.log = Loadable::Ready(Arc::new(log_page(commits, None)));
    next.history_state.log_rev += 1;
    state.repos.insert(0, next);
    state.active_repo = Some(RepoId(2));
    install_index(&mut state, index);
    refresh_behind_a_diff(cx, &view, &store, &state);
    wait_until(cx, "the hidden tab takes its index", |cx| {
        cx.update(|_, app| history.read(app).indexed.presentation.is_some())
    });

    state.repos[0].diff_state.diff_target = None;
    state.repos[0].diff_state.diff_state_rev += 1;
    assert_eq!(
        refresh_indexed(cx, &view, &store, &state, 103),
        (0, 0.0, 103)
    );
}

#[gpui::test]
fn indexed_history_bootstrap_preserves_worktree_row_anchor(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: None,
        }),
    );
    state.repos[0].worktree_dirty = Loadable::Ready(Arc::new(vec![dirty(
        "/tmp/indexed-worktree",
        commits[50].id.as_ref(),
    )]));
    state.repos[0].worktree_dirty_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    scroll(cx, &view, Some(50));
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    assert_eq!(logical_top(cx, &view), (50, 7.0, 5001));
}

#[gpui::test]
fn a_commit_stays_in_place_when_the_worktree_row_at_the_top_goes_away(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(200);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    install_index(&mut state, index);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    let mut scan = |cx: &mut gpui::VisualTestContext, found: &[(&str, usize)]| {
        let found: Vec<_> = found
            .iter()
            .map(|&(name, head)| (name, commits[head].id.as_ref()))
            .collect();
        set_dirty_worktrees(&mut state.repos[0], &found);
        refresh_indexed(cx, &view, &store, &state, 200 + found.len());
        let dirty = state.repos[0].worktree_dirty.ready().unwrap();
        cx.update(|_, app| assert!(Arc::ptr_eq(&history.read(app).indexed.worktrees, dirty)));
    };
    let commit_50 = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let history = history.read(app);
            let scroll = history.scroll_interaction.borrow();
            let logical = scroll.logical.as_ref().unwrap();
            let row = history.indexed.plan.list_ix_for_visible(50);
            row as f64 * logical.height - logical.position()
        })
    };

    // The dirty worktrees with their commits, which of them is at the top, and
    // what the next scan finds.
    for (before, at_top, after) in [
        (vec![("a", 50)], 0, vec![]),
        (vec![("a", 50), ("b", 50)], 0, vec![("b", 50)]),
        (vec![("a", 50), ("b", 50)], 1, vec![("a", 50)]),
        (vec![("a", 50), ("b", 50)], 0, vec![("b", 10)]),
        (vec![("a", 10), ("b", 50)], 1, vec![]),
        (vec![("a", 50)], 0, vec![("renamed", 50)]),
        (vec![("a", 50)], 0, vec![("b", 10)]),
    ] {
        scan(cx, &before);
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                let row = history.indexed.plan.list_ix_for_worktree(at_top).unwrap();
                let mut scroll = history.scroll_interaction.borrow_mut();
                let logical = scroll.logical.as_mut().unwrap();
                logical.set_position(row as f64 * logical.height + 7.0);
                cx.notify();
            });
        });
        let place = commit_50(cx);
        scan(cx, &after);
        assert_eq!(commit_50(cx), place, "{before:?}, then {after:?}");
    }
}

#[gpui::test]
fn indexed_history_handoff_never_replaces_visible_commits_with_placeholders(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: None,
        }),
    );
    scroll(cx, &view, Some(40));
    for (total, next) in [(5000, index), (5010, indexed_fixture(5010).0)] {
        install_index(&mut state, next);
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
        wait_until(cx, "hydrated atomic handoff", |cx| {
            cx.update(|_, app| {
                let history = view.read(app).main_pane.read(app).history_view.read(app);
                if history.indexed.presentation.is_none() {
                    return false;
                }
                let logical = history.scroll_interaction.borrow().logical.clone().unwrap();
                let window = history
                    .indexed
                    .window
                    .as_ref()
                    .expect("published index must include a window");
                for row in logical.visible_range() {
                    if let Some(crate::view::caches::HistoryListRow::Commit { visible_ix }) =
                        history.indexed.plan.row_at(row)
                    {
                        let ix = visible_ix - window.start;
                        assert!(
                            window.loaded[ix],
                            "visible commit {row} became a placeholder"
                        );
                        assert_eq!(window.cache.page.commits[ix].summary.as_ref(), "commit");
                    }
                }
                logical.total == total
            })
        });
    }
    assert_eq!(logical_top(cx, &view), (50, 7.0, 5010));
}

#[gpui::test]
fn indexed_history_skeleton_waits_300ms_and_hydrates_without_a_minimum_dwell(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: None,
        }),
    );
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(
            history.scenario_indexed_window().is_none(),
            "bootstrap rows must not satisfy indexed readiness"
        );
    });
    install_index(&mut state, index.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    cx.update(|window, app| {
        let entity = view.read(app).main_pane.read(app).history_view.clone();
        entity.update(app, |history, cx| {
            let mut scroll = history.scroll_interaction.borrow_mut();
            let logical = scroll.logical.as_mut().unwrap();
            logical.set_position(650.0 * logical.height + 7.0);
            cx.notify();
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("history_skeleton_650").is_none());
    cx.executor().advance_clock(Duration::from_millis(299));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("history_skeleton_650").is_none());
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let placeholder = cx
        .debug_bounds("history_skeleton_650")
        .expect("skeleton deadline must repaint without more input");
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(matches!(history.scenario_indexed_window(), Some((5000, first, last, false)) if first <= 650 && last > 650),
            "scrolling to placeholders must not satisfy the jump witness");
    });
    state.repos[0]
        .history_state
        .indexed
        .range_errors
        .insert(512, "read failed".to_owned());
    state.repos[0].history_state.indexed.rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    assert!(cx.debug_bounds("history_loading_error_650").is_some());
    assert!(cx.debug_bounds("history_skeleton_650").is_none());
    state.repos[0].history_state.indexed.range_errors.clear();
    let before = logical_top(cx, &view);
    state.repos[0].history_state.indexed.range_index = Some(index.clone());
    state.repos[0].history_state.indexed.ranges.insert(
        512,
        Arc::new(gitcomet_core::history_index::HistoryRange {
            body_previews: None,
            snapshot: index.snapshot.clone(),
            start: 512,
            commits: commits[512..768].to_vec(),
        }),
    );
    state.repos[0].history_state.indexed.rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "commit replaces skeleton immediately", |cx| {
        cx.debug_bounds("history_row_650").is_some()
    });
    let real = cx.debug_bounds("history_row_650").unwrap();
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(
            matches!(history.scenario_indexed_window(), Some((5000, _, _, true))),
            "hydrated visible rows must satisfy the jump witness"
        );
    });
    assert_eq!(real.size.height, placeholder.size.height);
    assert_eq!(real.origin.y, placeholder.origin.y);
    assert!(cx.debug_bounds("history_skeleton_650").is_none());
    assert_eq!(logical_top(cx, &view), before);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(
        cx.debug_bounds("history_skeleton_650").is_none(),
        "obsolete timer resurrected loading rows"
    );
}

#[gpui::test]
fn history_startup_keeps_recent_rows_interactive_with_a_capped_draggable_thumb(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: Some(LogCursor {
                last_seen: commits[199].id.clone(),
                resume_from: None,
                resume_token: None,
            }),
        }),
    );
    state.repos[0].history_state.indexed.loading = true;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    let first = cx
        .debug_bounds("history_row_0")
        .expect("first page is already interactive");
    let thumb = point(first.right() + px(8.0), first.top() + px(28.0));
    cx.simulate_mouse_down(thumb, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .scroll_interaction
                .borrow()
                .dragging
        );
    });
    cx.simulate_mouse_move(
        point(thumb.x, thumb.y + px(100.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    let before = top(cx, &view);
    assert_ne!(before.0, commits[0].id);
    install_index(&mut state, index);
    state.repos[0].history_state.indexed.loading = false;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    cx.run_until_parked();
    assert_eq!(
        top(cx, &view),
        before,
        "held thumb cannot publish a new extent"
    );
    cx.simulate_mouse_up(
        point(thumb.x, thumb.y + px(100.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    wait_until(cx, "full range after releasing thumb", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let scroll = history.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref().unwrap();
        assert_eq!(
            history
                .indexed
                .presentation
                .as_ref()
                .unwrap()
                .graph
                .projection
                .commit_id(logical.top),
            Some(before.0.clone())
        );
    });
}

#[gpui::test]
fn history_initial_skeleton_is_decorative_and_old_query_timers_are_cancelled(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits(100),
            next_cursor: None,
        }),
    );
    state.repos[0].history_state.log = Loadable::Loading;
    state.repos[0].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    assert!(cx.debug_bounds("history_skeleton_0").is_none());
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("history_skeleton_0").is_some());
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(history.history_cache.is_none());
        assert!(
            history.scroll_interaction.borrow().logical.is_none(),
            "decorations must not invent an indexed extent"
        );
    });
    state.repos[0].history_state.history_author_filter = Some("another author".to_owned());
    state.repos[0].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    assert!(
        cx.debug_bounds("history_skeleton_0").is_none(),
        "a new query starts its own grace period"
    );
    cx.executor().advance_clock(Duration::from_millis(299));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("history_skeleton_0").is_none());
    let page = Arc::new(LogPage {
        commits: Vec::new(),
        next_cursor: None,
    });
    state.repos[0].history_state.log = Loadable::Ready(page.clone());
    state.repos[0].history_state.log = Loadable::Ready(page);
    state.repos[0].history_state.log_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("history_skeleton_0").is_none());
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        assert!(
            !history
                .loading
                .status_visible(app.background_executor().now())
        );
    });
}

#[gpui::test]
fn graph_column_width_holds_through_bootstrap_and_indexed_publish(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(
        cx,
        Arc::new(LogPage {
            commits: commits[..200].to_vec(),
            next_cursor: None,
        }),
    );
    let graph_width = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .history_col_graph_design
        })
    };
    assert_eq!(
        graph_width(cx),
        HISTORY_COL_GRAPH_PX,
        "the bootstrap page must not resize the graph column"
    );
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed presentation", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
            && cx.update(|_, app| {
                view.read(app)
                    .main_pane
                    .read(app)
                    .history_view
                    .read(app)
                    .indexed
                    .presentation
                    .is_some()
            })
    });
    assert_eq!(
        graph_width(cx),
        HISTORY_COL_GRAPH_PX,
        "the indexed publish must not resize the graph column"
    );
}

#[gpui::test]
fn cached_indexed_selection_paints_the_lane_with_its_row(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture_with_width(600, 2, false);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    install_index(&mut state, index);
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready("flow".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("flow", commits[0].id.as_ref()),
        branch("curves", commits[1].id.as_ref()),
    ]));
    repo.branches_rev += 1;
    repo.history_state.selected_commit = Some(commits[0].id.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed rows", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, cx| {
            let window = history.indexed.window.as_ref().unwrap();
            let rows = window.cache.base.graph_rows.clone();
            assert_ne!(rows[0].node_col, rows[1].node_col);
            // Consecutive keypresses navigate from the last intent. Until
            // the store confirms it, the renderer still shows the old row.
            history.note_history_selection(
                RepoId(1),
                HistoryPrimarySelection::Commit(commits[1].id.clone()),
            );
            history.prepare_indexed_window(cx);
            let repo = history.active_repo().unwrap();
            assert_eq!(
                history.history_navigation_selection(repo),
                Some(HistoryPrimarySelection::Commit(commits[1].id.clone()))
            );
            assert_eq!(
                history_primary_selection(repo),
                Some(HistoryPrimarySelection::Commit(commits[0].id.clone()))
            );
            let painted = history
                .indexed
                .window
                .as_ref()
                .unwrap()
                .selected_lane
                .as_ref()
                .unwrap();
            assert_eq!(painted.branch.as_deref(), Some("flow"));
            history.pending_history_selections.clear();
            for (ix, name) in [(1, "curves"), (2, "flow"), (3, "curves")] {
                state.repos[0].history_state.selected_commit = Some(commits[ix].id.clone());
                state.repos[0].history_state.selected_commit_rev += 1;
                history.state = Arc::new(state.clone());
                history.prepare_indexed_window(cx);
                let window = history.indexed.window.as_ref().unwrap();
                assert!(Arc::ptr_eq(&rows, &window.cache.base.graph_rows));
                let selection = window.selected_lane.as_ref().unwrap();
                assert_eq!(
                    selection.lane.primary_at(ix, rows[ix].node_col),
                    Some(rows[ix].node_color_ix)
                );
                assert_eq!(selection.branch.as_deref(), Some(name));
            }
            history.history_highlight_commit_chain = false;
            history.prepare_indexed_window(cx);
            let window = history.indexed.window.as_ref().unwrap();
            assert!(window.selected_lane.is_none());
        });
    });
}

#[gpui::test]
fn indexed_history_unrelated_updates_reuse_text_and_graph_windows(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index.clone());
    state.repos[0].history_state.indexed.range_index = Some(index.clone());
    state.repos[0].history_state.indexed.ranges.insert(
        0,
        Arc::new(gitcomet_core::history_index::HistoryRange {
            body_previews: None,
            snapshot: index.snapshot.clone(),
            start: 0,
            commits: commits[..256].to_vec(),
        }),
    );
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed window", |cx| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .indexed
                .window
                .is_some()
        })
    });
    let cached = cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .indexed
            .window
            .clone()
            .unwrap()
    });
    for progress in [true, false] {
        let history = &mut state.repos[0].history_state.indexed;
        if progress {
            history.status_rev += 1;
            history.progress = Some(gitcomet_core::history_index::HistoryIndexProgress {
                scanned: 40_000,
                matched: 30_000,
            });
        } else {
            history.rev += 1;
            history.ranges.insert(
                4096,
                Arc::new(gitcomet_core::history_index::HistoryRange {
                    body_previews: None,
                    snapshot: index.snapshot.clone(),
                    start: 4096,
                    commits: commits[4096..4352].to_vec(),
                }),
            );
        }
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
        cx.run_until_parked();
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            assert!(std::rc::Rc::ptr_eq(
                &cached,
                history.indexed.window.as_ref().unwrap()
            ));
        });
    }
    // Decoration and selection updates retain the complete immutable text page.
    state.repos[0].history_state.selected_commit = Some(commits[1].id.clone());
    state.repos[0].history_state.selected_commit_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    for tags in [false, true] {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .clone()
                .update(app, |history, cx| {
                    history.history_highlight_commit_chain = true;
                    history.history_show_tags = tags;
                    cx.notify();
                });
        });
        cx.run_until_parked();
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            let next = history.indexed.window.as_ref().unwrap();
            assert!(Arc::ptr_eq(&cached.cache.page, &next.cache.page));
            assert!(Arc::ptr_eq(
                &cached.cache.base.graph_rows,
                &next.cache.base.graph_rows
            ));
            assert!(next.selected_lane.is_some());
        });
    }
}

#[derive(Clone, Copy)]
enum IndexedSignatureTooltipChange {
    Wheel,
    Programmatic,
    BadgeRemoval,
    Publication,
}

fn indexed_signature_tooltip_is_retracted(
    cx: &mut gpui::TestAppContext,
    change: IndexedSignatureTooltipChange,
) {
    use gitcomet_core::domain::{CommitSignature, SignatureFormat, SignatureStatus};

    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index.clone());
    let history = &mut state.repos[0].history_state;
    history.indexed.range_index = Some(index.clone());
    history.indexed.ranges.insert(
        512,
        Arc::new(gitcomet_core::history_index::HistoryRange {
            body_previews: None,
            snapshot: index.snapshot.clone(),
            start: 512,
            commits: commits[512..768].to_vec(),
        }),
    );
    history.commit_signatures = Arc::new(
        [(
            commits[600].id.clone(),
            CommitSignature {
                status: SignatureStatus::Good,
                format: SignatureFormat::Ssh,
                signer: Some("Ada".into()),
                key_id: Some("test-key".into()),
            },
        )]
        .into_iter()
        .collect(),
    );
    history.commit_signatures_rev = 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "indexed signature viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|_, app| {
        history.update(app, |history, cx| {
            let mut scroll = history.scroll_interaction.borrow_mut();
            let logical = scroll.logical.as_mut().unwrap();
            logical.set_position(600.0 * logical.height);
            cx.notify();
        });
    });
    wait_until(cx, "indexed signed row beyond bootstrap", |cx| {
        cx.debug_bounds("history_row_600").is_some()
    });
    let row = cx.debug_bounds("history_row_600").unwrap();
    let mut hover = None;
    let mut x = row.right() - px(4.0);
    while x > row.left() {
        let position = point(x, row.center().y);
        cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
        cx.run_until_parked();
        if cx.update(|_, app| history.read(app).row_hover(app))
            == Some((600, HistoryRowHoverArea::Signature))
        {
            hover = Some(position);
            break;
        }
        x -= px(4.0);
    }
    let hover = hover.expect("loaded indexed commit must paint a hoverable signature badge");
    assert!(crate::view::test_support::tooltip_text(cx, &view).is_some());
    let (cached, presentation) = cx.update(|_, app| {
        let history = history.read(app);
        (
            history.indexed.window.clone().unwrap(),
            history.indexed.presentation.clone().unwrap(),
        )
    });
    match change {
        IndexedSignatureTooltipChange::Wheel => cx.simulate_event(gpui::ScrollWheelEvent {
            position: hover,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-1000.0))),
            ..Default::default()
        }),
        IndexedSignatureTooltipChange::Programmatic => cx.update(|_, app| {
            history.update(app, |history, cx| {
                let mut scroll = history.scroll_interaction.borrow_mut();
                let logical = scroll.logical.as_mut().unwrap();
                logical.set_position(640.0 * logical.height);
                cx.notify();
            });
        }),
        IndexedSignatureTooltipChange::BadgeRemoval
        | IndexedSignatureTooltipChange::Publication => {
            if matches!(change, IndexedSignatureTooltipChange::BadgeRemoval) {
                state.repos[0].history_state.commit_signatures = Arc::default();
                state.repos[0].history_state.commit_signatures_rev += 1;
            } else {
                state.repos[0].branches_rev += 1;
            }
            let state = Arc::new(state);
            store.replace_snapshot_for_test(state.clone());
            cx.update(|_, app| {
                view.read(app)
                    .ui_model
                    .clone()
                    .update(app, |model, cx| model.set_state(state, cx));
            });
        }
    }
    if matches!(change, IndexedSignatureTooltipChange::Publication) {
        wait_until(cx, "replacement indexed presentation", |cx| {
            cx.update(|_, app| {
                history
                    .read(app)
                    .indexed
                    .presentation
                    .as_ref()
                    .is_some_and(|next| !Arc::ptr_eq(&presentation, next))
            })
        });
    }
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    assert_eq!(crate::view::test_support::tooltip_text(cx, &view), None);
    assert_eq!(cx.update(|_, app| history.read(app).row_hover(app)), None);
    if matches!(change, IndexedSignatureTooltipChange::BadgeRemoval) {
        cx.update(|_, app| {
            assert!(
                std::rc::Rc::ptr_eq(&cached, history.read(app).indexed.window.as_ref().unwrap()),
                "badge updates must retain the text and graph window"
            )
        });
    }
}

#[gpui::test]
fn indexed_history_signature_tooltip_clears_on_wheel(cx: &mut gpui::TestAppContext) {
    indexed_signature_tooltip_is_retracted(cx, IndexedSignatureTooltipChange::Wheel);
}

#[gpui::test]
fn indexed_history_signature_tooltip_clears_on_programmatic_scroll(cx: &mut gpui::TestAppContext) {
    indexed_signature_tooltip_is_retracted(cx, IndexedSignatureTooltipChange::Programmatic);
}

#[gpui::test]
fn indexed_history_signature_removal_reuses_the_window_and_clears_its_tooltip(
    cx: &mut gpui::TestAppContext,
) {
    indexed_signature_tooltip_is_retracted(cx, IndexedSignatureTooltipChange::BadgeRemoval);
}

#[gpui::test]
fn indexed_history_signature_tooltip_clears_on_publication(cx: &mut gpui::TestAppContext) {
    indexed_signature_tooltip_is_retracted(cx, IndexedSignatureTooltipChange::Publication);
}

#[gpui::test]
#[ignore = "production GPUI input, window publication and draw benchmark"]
fn indexed_history_real_frame_benchmark(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::history_perf::{self, Work};
    let width = std::env::var("GITCOMET_BENCH_GRAPH_WIDTH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5261);
    let graph_pixels = std::env::var("GITCOMET_BENCH_GRAPH_PIXELS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(HISTORY_COL_GRAPH_PX);
    let scale: u32 = std::env::var("GITCOMET_BENCH_UI_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    // Visible rows; sweeping it separates the rows' cost from the window's.
    let rows: f32 = std::env::var("GITCOMET_BENCH_ROWS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(38.0);
    cx.update(|app| {
        crate::ui_scale::set_default(app, scale);
    });
    let merges = std::env::var_os("GITCOMET_BENCH_GRAPH_MERGES").is_some();
    let published = std::env::var_os("GITCOMET_BENCH_PUBLISHED").is_some();
    let (index, commits) = indexed_fixture_with_width(20_000, width, merges);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    if published {
        let tips = commits
            .iter()
            .take(width)
            .enumerate()
            .map(|(lane, commit)| {
                remote_branch("origin", &format!("branch-{lane}"), commit.id.as_ref())
            })
            .collect();
        state.repos[0].remote_branches = Loadable::Ready(Arc::new(tips));
        state.repos[0].remote_branches_rev += 1;
    }
    cx.update(|window, _| {
        // Test windows bypass the application's window creation hook.
        crate::ui_scale::apply_to_window(window, scale);
        assert_eq!(
            crate::ui_scale::design_scale_factor_from_window(window),
            scale as f32 / 100.0
        );
    });
    cx.simulate_resize(gpui::size(
        px(1800.0 * scale as f32 / 100.0),
        px(1300.0 * scale as f32 / 100.0),
    ));
    install_index(&mut state, index.clone());
    let history = &mut state.repos[0].history_state.indexed;
    history.range_index = Some(index.clone());
    for start in [0, 256].into_iter().chain((9984..17_664).step_by(256)) {
        history.ranges.insert(
            start,
            Arc::new(gitcomet_core::history_index::HistoryRange {
                body_previews: None,
                snapshot: index.snapshot.clone(),
                start,
                commits: commits[start..start + 256].to_vec(),
            }),
        );
    }
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed window", |cx| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .read(app)
                .indexed
                .window
                .is_some()
        })
    });
    cx.update(|window, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .clone()
            .update(app, |history, cx| {
                history.history_col_graph_design = graph_pixels;
                history.ui_scale_percent = scale;
                history.sync_history_column_widths_from_design();
                let mut interaction = history.scroll_interaction.borrow_mut();
                let logical = interaction.logical.as_mut().unwrap();
                logical.set_position(10_000.0 * logical.height);
                cx.notify();
            });
        window.refresh();
    });
    wait_until(cx, "wide window publication", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history.indexed.window.as_ref().is_some_and(|window| {
                window.start <= 10_000 && window.start + window.loaded.len() > 10_000
            })
        })
    });
    let (size, viewport, height) = cx.update(|window, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let indexed = history.indexed.window.as_ref().unwrap();
        let graph = &indexed.cache.base.graph_rows;
        assert!(!graph.is_empty() && graph.iter().all(|row| row.node_dotted != published));
        let scroll = history.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref().unwrap();
        (
            window.window_bounds().get_bounds().size,
            logical.viewport,
            logical.height,
        )
    });
    cx.simulate_resize(gpui::size(
        size.width,
        size.height - px(viewport as f32) + px(rows * height as f32),
    ));
    cx.run_until_parked();
    let mut timings = Vec::new();
    let mut paths = Vec::new();
    let mut draws = Vec::new();
    let mut input = Vec::new();
    let mut allocations = crate::perf_alloc::PerfAllocMetrics::default();
    let bounds = cx.debug_bounds("indexed_history_viewport").unwrap();
    // Production caches the shell views; tests mount them uncached because the
    // reuse path does not replay debug bounds. GITCOMET_BENCH_CACHED_VIEWS=1
    // switches to the shipping configuration once setup no longer needs them,
    // and two warm-up frames fill the caches before timing starts.
    let _cached_views = std::env::var_os("GITCOMET_BENCH_CACHED_VIEWS")
        .map(|_| crate::view::enable_stable_cached_views_for_test());
    for _ in 0..2 {
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
    }
    for frame in 0..100 {
        let _capture = history_perf::capture();
        let started = Instant::now();
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: bounds.center(),
            delta: gpui::ScrollDelta::Pixels(point(
                px(0.0),
                px(if frame % 2 == 0 { -3.25 } else { 3.25 }),
            )),
            ..Default::default()
        });
        cx.run_until_parked();
        input.push(started.elapsed().as_secs_f64() * 1000.0);
        let _draw_capture = history_perf::capture();
        let draw_started = Instant::now();
        // The default draw forces a refresh, as a hover change would. Set
        // GITCOMET_BENCH_NO_REFRESH=1 to time the notify-only frame a wheel
        // event produces when nothing else invalidated the window.
        let (_, allocation) = crate::perf_alloc::measure_allocations(|| {
            cx.update(|window, app| {
                if std::env::var_os("GITCOMET_BENCH_NO_REFRESH").is_none() {
                    window.refresh();
                }
                view.read(app)
                    .main_pane
                    .read(app)
                    .history_view
                    .clone()
                    .update(app, |_, cx| cx.notify());
                let _ = window.draw(app);
            })
        });
        allocations = allocations.saturating_add(allocation);
        draws.push(draw_started.elapsed().as_secs_f64() * 1000.0);
        timings.push(started.elapsed().as_secs_f64() * 1000.0);
        paths.push(history_perf::count(Work::PaintPath));
    }
    timings.sort_by(f64::total_cmp);
    draws.sort_by(f64::total_cmp);
    input.sort_by(f64::total_cmp);
    let mut metrics = serde_json::Map::new();
    metrics.insert(
        "profile".into(),
        serde_json::json!(if cfg!(debug_assertions) {
            "test"
        } else {
            "release"
        }),
    );
    metrics.insert("merge_into_first".into(), serde_json::json!(merges));
    metrics.insert("published".into(), serde_json::json!(published));
    metrics.insert("warm_draw_p95_ms".into(), serde_json::json!(draws[95]));
    metrics.insert(
        "draw_ms_p50_p95_p99".into(),
        serde_json::json!([draws[50], draws[95], draws[99]]),
    );
    metrics.insert(
        "input_publication_ms_p50_p95_p99".into(),
        serde_json::json!([input[50], input[95], input[99]]),
    );
    metrics.insert(
        "emitted_paths_max".into(),
        serde_json::json!(paths.iter().max()),
    );
    allocations.append_to_payload(&mut metrics);
    let suite = if merges {
        "indexed_history_merge_frames"
    } else {
        "indexed_history_frames"
    };
    let style = if published { "published_" } else { "" };
    let report = gitcomet_perf::sidecar::PerfSidecarReport::new(
        format!("{suite}/{style}{width}_columns/{graph_pixels}_pixels_{scale}_percent"),
        metrics,
    );
    gitcomet_perf::sidecar::write_criterion_sidecar(&report).unwrap();
    eprintln!(
        "GPUI draw width={width} graph_pixels={graph_pixels} scale={scale} draw_p50_ms={:.3} draw_p95_ms={:.3} draw_p99_ms={:.3} allocations_per_frame={:.1} bytes_per_frame={:.1}",
        draws[50],
        draws[95],
        draws[99],
        allocations.alloc_ops as f64 / 100.0,
        allocations.alloc_bytes as f64 / 100.0
    );
    eprintln!(
        "GPUI wheel + publication + draw width={width} graph_pixels={graph_pixels} scale={scale} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} paths_max={}",
        timings[50],
        timings[95],
        timings[99],
        paths.iter().max().unwrap()
    );
    // UI-thread cost of handing the shown window to a rebuild: jump a block
    // and time the synchronous part of the rebuild request. Measured last so
    // the in-flight rebuild cannot disturb the frames above.
    let mut rebuild_us = Vec::new();
    for step in 1..=5 {
        rebuild_us.push(cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .history_view
                .clone()
                .update(app, |history, cx| {
                    {
                        let mut interaction = history.scroll_interaction.borrow_mut();
                        let logical = interaction.logical.as_mut().unwrap();
                        logical.set_position((10_000.0 + 300.0 * step as f64) * logical.height);
                    }
                    let started = Instant::now();
                    history.prepare_indexed_window(cx);
                    started.elapsed().as_secs_f64() * 1e6
                })
        }));
        cx.run_until_parked();
    }
    rebuild_us.sort_by(f64::total_cmp);
    eprintln!(
        "GPUI window rebuild request ui_thread_us_min={:.1} median={:.1} max={:.1}",
        rebuild_us[0], rebuild_us[2], rebuild_us[4]
    );
}

/// A 15px UI font makes the row height fractional (37.43px). Layout snaps each
/// row's `top` and `h` to device pixels separately, so placing rows at
/// `k·h − within` left 1px gaps (37px rows, 38px apart at 1x).
#[gpui::test]
fn indexed_history_rows_tile_without_gaps_at_a_fractional_row_height(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|app| {
        crate::appearance::pin_density_for_test(app, crate::appearance::UiDensity::Comfortable);
        gitcomet_ui_kit::globals::update::<crate::appearance::Appearance, _>(app, |appearance| {
            appearance.ui_font_size_px = 15;
        });
    });
    let (index, commits) = indexed_fixture(400);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "indexed viewport", |cx| {
        cx.debug_bounds("indexed_history_viewport").is_some()
    });
    let raw_height = cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        crate::view::rows::history_row_height(history.ui_scale())
    });
    assert!(
        f32::from(raw_height).fract() > 0.1,
        "the fixture needs a fractional row height, got {raw_height:?}"
    );

    for scale in [1.0, 1.5, 2.0] {
        cx.update(|window, _| window.set_scale_factor(scale));
        for delta in [-7.3, -50.6, -404.37] {
            let bounds = cx.debug_bounds("indexed_history_viewport").unwrap();
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: bounds.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(delta))),
                ..Default::default()
            });
            for _ in 0..2 {
                cx.update(|window, app| {
                    window.refresh();
                    let _ = window.draw(app);
                });
                cx.run_until_parked();
            }
            let (top, within, _) = logical_top(cx, &view);
            assert!(
                within > 0.0,
                "scroll by {delta} should leave a sub-row offset"
            );
            let rows: Vec<_> = (top..top + 12)
                .map_while(|ix| {
                    cx.debug_bounds(Box::leak(format!("history_row_{ix}").into_boxed_str()))
                })
                .collect();
            assert!(rows.len() >= 8, "only {} rows laid out", rows.len());
            let device = |y: Pixels| (f32::from(y) * scale).round();
            for (ix, pair) in rows.windows(2).enumerate() {
                assert_eq!(
                    device(pair[0].bottom()),
                    device(pair[1].top()),
                    "scale {scale}, scroll {delta}: rows {} and {} do not meet",
                    top + ix,
                    top + ix + 1
                );
            }
        }
    }
}

#[gpui::test]
fn indexed_history_drops_the_labels_of_a_hidden_remote(cx: &mut gpui::TestAppContext) {
    let (index, commits) = indexed_fixture(10);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    state.repos[0].remote_branches = Loadable::Ready(Arc::new(
        ["origin", "upstream"]
            .map(|remote| remote_branch(remote, "main", commits[0].id.as_ref()))
            .to_vec(),
    ));
    state.repos[0].remote_branches_rev += 1;
    install_index(&mut state, index);
    let labels = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history
                .indexed
                .window
                .as_ref()
                .and_then(|window| window.cache.decorations.row_vms.first())
                .map(|row| row.branches_text.as_ref().to_owned())
        })
    };
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "both remotes label the tip", |cx| {
        labels(cx)
            .is_some_and(|text| text.contains("origin/main") && text.contains("upstream/main"))
    });

    crate::view::test_support::hide_remotes_in_history(&mut state.repos[0], &["upstream"]);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    wait_until(cx, "the hidden remote's label is gone", |cx| {
        labels(cx)
            .is_some_and(|text| text.contains("origin/main") && !text.contains("upstream/main"))
    });
}

fn window_previews(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> Vec<(CommitId, Option<String>)> {
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.read(app);
        let window = history.indexed.window.as_ref().expect("an indexed window");
        window
            .cache
            .page
            .commits
            .iter()
            .zip(&window.loaded)
            .zip(window.cache.base.row_vms.iter())
            .filter(|((_, loaded), _)| **loaded)
            .map(|((commit, _), row)| {
                (
                    commit.id.clone(),
                    row.body_preview.as_ref().map(|vm| vm.shared().to_string()),
                )
            })
            .collect()
    })
}

/// Rows first shown from the bootstrap page gain their message previews when
/// their block arrives, and a refresh to a new snapshot keeps each preview a
/// row already shows while the new snapshot's blocks are still unread.
#[gpui::test]
fn indexed_history_message_previews_arrive_with_blocks_and_survive_a_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let (index, commits) = indexed_fixture(5000);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits[..200].to_vec(), None)));
    install_index(&mut state, index.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "bootstrap window", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history.indexed.window.is_some()
        })
    });
    let bootstrap = window_previews(cx, &view);
    assert!(!bootstrap.is_empty());
    assert!(
        bootstrap.iter().all(|(_, preview)| preview.is_none()),
        "a bootstrap page carries no previews"
    );

    let expected = |id: &CommitId| {
        commits
            .iter()
            .position(|commit| &commit.id == id)
            .map(|row| format!("body {row}"))
    };
    state.repos[0].history_state.indexed.range_index = Some(index.clone());
    state.repos[0].history_state.indexed.ranges.insert(
        0,
        Arc::new(gitcomet_core::history_index::HistoryRange {
            body_previews: Some(
                (0..256)
                    .map(|row| Some(Arc::from(format!("body {row}"))))
                    .collect(),
            ),
            snapshot: index.snapshot.clone(),
            start: 0,
            commits: commits[..256].to_vec(),
        }),
    );
    state.repos[0].history_state.indexed.rev += 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "previews from the block", |cx| {
        window_previews(cx, &view)
            .iter()
            .all(|(id, preview)| preview.as_ref() == expected(id).as_ref())
    });

    let (next, _) = indexed_fixture(5010);
    install_index(&mut state, next);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state.clone()));
    wait_until(cx, "window of the refreshed snapshot", |cx| {
        cx.update(|_, app| {
            let history = view.read(app).main_pane.read(app).history_view.read(app);
            history
                .indexed
                .presentation
                .as_ref()
                .is_some_and(|shown| shown.graph.projection.index.len() == 5010)
                && history.indexed.window.is_some()
        })
    });
    let refreshed = window_previews(cx, &view);
    let carried: Vec<_> = refreshed
        .iter()
        .filter(|(id, _)| expected(id).is_some())
        .collect();
    assert!(
        !carried.is_empty(),
        "the refreshed window shows earlier rows"
    );
    for (id, preview) in carried {
        assert_eq!(
            preview.as_ref(),
            expected(id).as_ref(),
            "{id:?} lost its preview while the new blocks load"
        );
    }
}
