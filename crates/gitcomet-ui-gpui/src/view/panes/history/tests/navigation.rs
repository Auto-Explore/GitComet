use super::*;

mod external_diff;

struct NavigationFixture {
    root: Entity<GitCometView>,
    history: Entity<HistoryView>,
    store: AppStore,
    commits: Vec<Commit>,
}

fn mount_navigation(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
    count: usize,
) -> (NavigationFixture, &mut gpui::VisualTestContext) {
    let (index, commits) = super::refresh::indexed_fixture(count);
    // Most indexed destinations have no loaded text. Navigation must resolve
    // them against the projection, not stop at the end of this initial page.
    let loaded = if indexed { count.min(4) } else { count };
    let (root, cx, mut state, store) =
        super::refresh::mount(cx, Arc::new(log_page(commits[..loaded].to_vec(), None)));
    state.repos[0].history_state.selected_commit = Some(commits[0].id.clone());
    if indexed {
        install_index(&mut state, index.clone());
    }
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &root, Arc::new(state));
    let history = cx.update(|_, app| root.read(app).main_pane.read(app).history_view.clone());
    if indexed {
        wait_until(cx, "indexed navigation layout and publication", |cx| {
            cx.debug_bounds("indexed_history_viewport").is_some()
                && store.snapshot().repos[0]
                    .history_state
                    .indexed
                    .displayed_index
                    .as_ref()
                    .is_some_and(|shown| Arc::ptr_eq(shown, &index))
        });
    }
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_app_keys_for_test(app);
        crate::app::bind_text_input_keys_for_test(app);
        window.activate();
        let focus = history.read(app).history_panel_focus_handle.clone();
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    (
        NavigationFixture {
            root,
            history,
            store,
            commits,
        },
        cx,
    )
}

impl NavigationFixture {
    // Measure rendered geometry independently of the navigation helper.
    fn metrics(&self, cx: &mut gpui::VisualTestContext) -> (f64, f64, f64) {
        cx.update(|_, app| {
            self.history.update(app, |history, _| {
                if history.indexed.presentation.is_some() {
                    let scroll = history.scroll_interaction.borrow();
                    let logical = scroll.logical.as_ref().unwrap();
                    return (logical.position(), logical.viewport, logical.height);
                }
                let commits = history
                    .history_cache
                    .as_ref()
                    .unwrap()
                    .base
                    .visible_indices
                    .len();
                let count = history.ensure_history_list_plan().list_len(commits);
                let scroll = history.history_scroll.0.borrow();
                let size = scroll.last_item_size.unwrap();
                (
                    -f64::from(f32::from(scroll.base_handle.offset().y)),
                    f64::from(f32::from(size.item.height)),
                    f64::from(f32::from(size.contents.height)) / count as f64,
                )
            })
        })
    }

    fn page_rows(&self, cx: &mut gpui::VisualTestContext) -> usize {
        let (_, viewport, height) = self.metrics(cx);
        (viewport / height).floor().max(1.0) as usize
    }

    fn resize_to_rows(&self, cx: &mut gpui::VisualTestContext, rows: f64) {
        let (_, viewport, height) = self.metrics(cx);
        let size = cx.update(|window, _| window.window_bounds().get_bounds().size);
        cx.simulate_resize(gpui::size(
            size.width,
            size.height + px((rows * height - viewport) as f32),
        ));
        sync_view_with_store(cx, &self.root);
        assert_eq!(self.page_rows(cx), rows.floor() as usize);
    }

    fn assert_commit(&self, cx: &mut gpui::VisualTestContext, index: usize) {
        let expected = &self.commits[index].id;
        wait_for_store(cx, &self.root, "page destination selected", || {
            self.store.snapshot().repos[0]
                .history_state
                .selected_commit
                .as_ref()
                == Some(expected)
        });
        cx.update(|_, app| {
            let history = self.history.read(app);
            assert_eq!(
                history
                    .active_repo()
                    .unwrap()
                    .history_state
                    .selected_commit
                    .as_ref(),
                Some(expected)
            );
        });
    }

    fn assert_visible(&self, cx: &mut gpui::VisualTestContext, row: usize) {
        let (position, viewport, height) = self.metrics(cx);
        let top = row as f64 * height;
        assert!(top >= position - 0.01, "destination above the viewport");
        assert!(
            top + height <= position + viewport + 0.01,
            "destination below the viewport"
        );
    }
}

fn paging_tracks_viewport_and_repeated_keys(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 300);
    fixture.resize_to_rows(cx, 10.5);
    cx.simulate_keystrokes("pagedown");
    fixture.assert_commit(cx, 10);
    fixture.assert_visible(cx, 10);
    cx.simulate_keystrokes("pageup");
    fixture.assert_commit(cx, 0);
    fixture.assert_visible(cx, 0);
    cx.simulate_keystrokes("down");
    fixture.assert_commit(cx, 1);
    cx.simulate_keystrokes("up");
    fixture.assert_commit(cx, 0);

    // No store snapshot is synchronized between these inputs. Each key must
    // step from the previous intent, and only its final target is selected.
    cx.simulate_keystrokes("pagedown pagedown pagedown");
    cx.update(|_, app| {
        let history = fixture.history.read(app);
        assert_eq!(history.pending_history_selections.len(), 3);
    });
    fixture.assert_commit(cx, 30);
    fixture.assert_visible(cx, 30);

    fixture.resize_to_rows(cx, 20.5);
    cx.simulate_keystrokes("pagedown");
    fixture.assert_commit(cx, 50);
    fixture.assert_visible(cx, 50);

    cx.update(|window, app| {
        crate::ui_scale::set_default(app, 150);
        crate::ui_scale::apply_to_window(window, 150);
        fixture.history.update(app, |history, cx| {
            history.ui_scale_percent = 150;
            cx.notify();
        });
        window.refresh();
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    let rows = fixture.page_rows(cx);
    assert!(
        rows > 0 && rows < 20,
        "larger rows reduce the page distance"
    );
    cx.simulate_keystrokes("pagedown");
    fixture.assert_commit(cx, 50 + rows);
    fixture.assert_visible(cx, 50 + rows);
}

#[gpui::test]
fn cached_history_paging_tracks_viewport_and_repeated_keys(cx: &mut gpui::TestAppContext) {
    paging_tracks_viewport_and_repeated_keys(cx, false);
}

#[gpui::test]
fn indexed_history_paging_tracks_viewport_and_repeated_keys(cx: &mut gpui::TestAppContext) {
    paging_tracks_viewport_and_repeated_keys(cx, true);
}

fn paging_clamps_and_respects_focus(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 3);
    assert!(fixture.page_rows(cx) > 3);
    cx.simulate_keystrokes("pagedown pagedown");
    fixture.assert_commit(cx, 2);
    fixture.assert_visible(cx, 2);
    cx.simulate_keystrokes("pageup pageup");
    fixture.assert_commit(cx, 0);
    fixture.assert_visible(cx, 0);

    // Modified keys belong to text selection, repository tabs and other
    // contexts, even when the history list has focus.
    cx.simulate_keystrokes("shift-pagedown alt-pagedown secondary-pagedown");
    cx.update(|_, app| {
        assert!(
            fixture
                .history
                .read(app)
                .pending_history_selections
                .is_empty()
        );
    });
    cx.simulate_keystrokes("secondary-f");
    sync_view_with_store(cx, &fixture.root);
    cx.update(|window, app| {
        let history = fixture.history.read(app);
        let input = &history.find.as_ref().unwrap().input;
        assert!(input.read(app).focus_handle().is_focused(window));
    });
    cx.simulate_keystrokes("pagedown pageup");
    cx.update(|_, app| {
        assert!(
            fixture
                .history
                .read(app)
                .pending_history_selections
                .is_empty()
        );
    });
    fixture.assert_commit(cx, 0);

    cx.simulate_keystrokes("escape pagedown");
    fixture.assert_commit(cx, 2);
}

#[gpui::test]
fn cached_history_paging_clamps_and_respects_focus(cx: &mut gpui::TestAppContext) {
    paging_clamps_and_respects_focus(cx, false);
}

#[gpui::test]
fn indexed_history_paging_clamps_and_respects_focus(cx: &mut gpui::TestAppContext) {
    paging_clamps_and_respects_focus(cx, true);
}

fn home_end_select_first_and_last_row(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 3);
    cx.simulate_keystrokes("end");
    fixture.assert_commit(cx, 2);
    cx.simulate_keystrokes("home");
    fixture.assert_commit(cx, 0);

    for (key, commit) in [("end", 2), ("home", 0)] {
        let mut state = (*fixture.store.snapshot()).clone();
        state.repos[0].history_state.selected_commit = None;
        fixture
            .store
            .replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
        sync_view_with_store(cx, &fixture.root);
        cx.simulate_keystrokes(key);
        fixture.assert_commit(cx, commit);
    }

    // Without history focus (find input focused), the keys do nothing.
    cx.simulate_keystrokes("secondary-f");
    sync_view_with_store(cx, &fixture.root);
    let before = cx.update(|_, app| fixture.history.read(app).pending_history_selections.len());
    cx.simulate_keystrokes("end");
    cx.update(|_, app| {
        assert_eq!(
            fixture.history.read(app).pending_history_selections.len(),
            before
        );
    });
    fixture.assert_commit(cx, 0);
}

#[gpui::test]
fn cached_history_home_end_select_first_and_last_row(cx: &mut gpui::TestAppContext) {
    home_end_select_first_and_last_row(cx, false);
}

#[gpui::test]
fn indexed_history_home_end_select_first_and_last_row(cx: &mut gpui::TestAppContext) {
    home_end_select_first_and_last_row(cx, true);
}

fn paging_includes_worktree_rows(cx: &mut gpui::TestAppContext, indexed: bool) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind, WorktreeDirtySummary};

    let (fixture, cx) = mount_navigation(cx, indexed, 100);
    let path = PathBuf::from("/tmp/history-page-linked-worktree");
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    repo.history_state.selected_commit = None;
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "README.md".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
    }]));
    repo.worktree_status_rev += 1;
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: path.clone(),
        head: Some(fixture.commits[9].id.clone()),
        branch: Some("linked".into()),
        detached: false,
        added: 1,
        modified: 0,
        deleted: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        line_stats: Default::default(),
    }]));
    repo.worktree_dirty_rev += 1;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
    fixture.resize_to_rows(cx, 10.5);

    // The working tree is row 0. The linked worktree sits at row 10,
    // immediately above commit 9, so exactly one page must select it.
    cx.simulate_keystrokes("pagedown");
    wait_for_store(
        cx,
        &fixture.root,
        "linked worktree selected by page",
        || {
            fixture.store.snapshot().repos[0]
                .history_state
                .worktree_selection
                .as_ref()
                == Some(&path)
        },
    );
    fixture.assert_visible(cx, 10);
    cx.simulate_keystrokes("pagedown");
    fixture.assert_commit(cx, 18);
    fixture.assert_visible(cx, 20);
    cx.simulate_keystrokes("pageup pageup");
    wait_for_store(cx, &fixture.root, "working tree selected by page", || {
        let snapshot = fixture.store.snapshot();
        let history = &snapshot.repos[0].history_state;
        history.selected_commit.is_none() && history.worktree_selection.is_none()
    });
    fixture.assert_visible(cx, 0);
}

#[gpui::test]
fn cached_history_paging_includes_worktree_rows(cx: &mut gpui::TestAppContext) {
    paging_includes_worktree_rows(cx, false);
}

#[gpui::test]
fn indexed_history_paging_includes_worktree_rows(cx: &mut gpui::TestAppContext) {
    paging_includes_worktree_rows(cx, true);
}

#[gpui::test]
fn cached_history_paging_uses_retained_rows_while_loading(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 100);
    fixture.resize_to_rows(cx, 10.5);
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    let Loadable::Ready(page) = &repo.history_state.log else {
        panic!("loaded fixture")
    };
    repo.history_state.retained_log_while_loading = Some(page.clone());
    repo.history_state.log = Loadable::Loading;
    repo.history_state.log_rev += 1;
    repo.history_state.log = Loadable::Loading;
    repo.history_state.log_rev += 1;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
    cx.simulate_keystrokes("pagedown");
    fixture.assert_commit(cx, 10);
    fixture.assert_visible(cx, 10);
}

#[gpui::test]
fn history_paging_without_rows_or_layout_is_safe(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(BlockingBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        let history = view.read(app).main_pane.read(app).history_view.clone();
        history.update(app, |history, cx| {
            assert_eq!(history.history_page_rows(), 1);
            assert!(!history.history_select_page(1, cx));
            assert!(!history.history_select_page(-1, cx));
            assert!(history.pending_history_selections.is_empty());
        });
    });
}

/// With nothing selected, a page key enters the list at its first row in
/// both modes. Cached history jumped to its last loaded row on PageUp, and
/// indexed history skipped the whole first page on PageDown.
fn paging_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 100);
    fixture.resize_to_rows(cx, 10.5);
    for key in ["pageup", "pagedown"] {
        let mut state = (*fixture.store.snapshot()).clone();
        state.repos[0].history_state.selected_commit = None;
        fixture
            .store
            .replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
        sync_view_with_store(cx, &fixture.root);
        cx.simulate_keystrokes(key);
        fixture.assert_commit(cx, 0);
        fixture.assert_visible(cx, 0);
    }
}

#[gpui::test]
fn cached_history_paging_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext) {
    paging_without_selection_enters_at_the_first_row(cx, false);
}

#[gpui::test]
fn indexed_history_paging_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext) {
    paging_without_selection_enters_at_the_first_row(cx, true);
}

/// Holding a page key at either end must not re-select the same row on every
/// repeat; each re-selection dispatches to the store and re-scrolls.
fn paging_at_a_boundary_keeps_the_selection(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 3);
    for (key, last) in [("pageup", 0), ("pagedown", 2)] {
        cx.simulate_keystrokes(key);
        fixture.assert_commit(cx, last);
        cx.simulate_keystrokes(&format!("{key} {key}"));
        cx.update(|_, app| {
            assert!(
                fixture
                    .history
                    .read(app)
                    .pending_history_selections
                    .is_empty(),
                "{key} at the boundary re-selected the current row"
            );
        });
        fixture.assert_commit(cx, last);
    }
}

#[gpui::test]
fn cached_history_paging_at_a_boundary_keeps_the_selection(cx: &mut gpui::TestAppContext) {
    paging_at_a_boundary_keeps_the_selection(cx, false);
}

#[gpui::test]
fn indexed_history_paging_at_a_boundary_keeps_the_selection(cx: &mut gpui::TestAppContext) {
    paging_at_a_boundary_keeps_the_selection(cx, true);
}

impl NavigationFixture {
    fn open_diff_of(&self, cx: &mut gpui::VisualTestContext, index: usize) {
        self.select_diff(cx, index);
        assert!(self.history_hidden(cx), "the diff takes the main pane");
    }

    fn select_diff(&self, cx: &mut gpui::VisualTestContext, index: usize) {
        let target = DiffTarget::commit(self.commits[index].id.clone(), PathBuf::from("a.rs"));
        self.store.dispatch(Msg::SelectDiff {
            repo_id: RepoId(1),
            target: target.clone(),
        });
        wait_for_store(cx, &self.root, "diff opened", || {
            self.store.snapshot().repos[0]
                .diff_state
                .diff_target
                .as_ref()
                == Some(&target)
        });
    }

    fn history_hidden(&self, cx: &mut gpui::VisualTestContext) -> bool {
        cx.update(|_, app| {
            self.root.read(app).main_pane.read(app).active_content(app)
                == crate::view::panes::main::MainPaneContent::Diff
        })
    }

    fn click(&self, cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let center = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should render"))
            .center();
        cx.simulate_click(center, gpui::Modifiers::default());
        sync_view_with_store(cx, &self.root);
    }

    fn selected(&self) -> Option<CommitId> {
        self.store.snapshot().repos[0]
            .history_state
            .selected_commit
            .clone()
    }

    fn step_buttons(&self, cx: &mut gpui::VisualTestContext) -> (bool, bool) {
        sync_view_with_store(cx, &self.root);
        cx.update(|_, app| {
            self.root
                .read(app)
                .details_pane
                .read(app)
                .commit_step_availability
        })
    }

    fn focus_diff(&self, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, app| {
            let focus = self
                .root
                .read(app)
                .diff_renderer
                .read(app)
                .diff_panel_focus_handle
                .clone();
            window.focus(&focus, app);
            let _ = window.draw(app);
        });
        cx.run_until_parked();
    }
}

fn arrows_step_while_a_diff_hides_history(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 8);
    // Indexed history loaded rows 0..4; row 4 has only its projection.
    cx.simulate_keystrokes("down down down");
    fixture.assert_commit(cx, 3);
    fixture.open_diff_of(cx, 3);

    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 4);
    assert!(fixture.history_hidden(cx), "stepping keeps the diff open");
    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 5);
    fixture.click(cx, "commit_details_previous_commit");
    fixture.assert_commit(cx, 4);
    assert!(fixture.history_hidden(cx));
}

#[gpui::test]
fn cached_history_arrows_step_while_a_diff_hides_history(cx: &mut gpui::TestAppContext) {
    arrows_step_while_a_diff_hides_history(cx, false);
}

#[gpui::test]
fn indexed_history_arrows_step_while_a_diff_hides_history(cx: &mut gpui::TestAppContext) {
    arrows_step_while_a_diff_hides_history(cx, true);
}

fn commit_keys_step_from_history_and_the_diff(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    cx.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 1);

    fixture.open_diff_of(cx, 1);
    fixture.focus_diff(cx);
    cx.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 2);
    cx.simulate_keystrokes("alt-shift-up alt-shift-up");
    fixture.assert_commit(cx, 0);
    assert!(fixture.history_hidden(cx));
}

#[gpui::test]
fn cached_history_commit_keys_step_from_history_and_the_diff(cx: &mut gpui::TestAppContext) {
    commit_keys_step_from_history_and_the_diff(cx, false);
}

#[gpui::test]
fn indexed_history_commit_keys_step_from_history_and_the_diff(cx: &mut gpui::TestAppContext) {
    commit_keys_step_from_history_and_the_diff(cx, true);
}

fn commit_arrows_dim_and_stop_at_either_end(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 3);
    fixture.open_diff_of(cx, 0);
    assert_eq!(
        fixture.step_buttons(cx),
        (false, true),
        "nothing above the newest"
    );
    fixture.click(cx, "commit_details_previous_commit");
    assert_eq!(fixture.selected(), Some(fixture.commits[0].id.clone()));

    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 1);
    assert_eq!(fixture.step_buttons(cx), (true, true));
    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 2);
    assert_eq!(
        fixture.step_buttons(cx),
        (true, false),
        "nothing below the oldest"
    );
    fixture.click(cx, "commit_details_next_commit");
    assert_eq!(fixture.selected(), Some(fixture.commits[2].id.clone()));
}

#[gpui::test]
fn cached_history_commit_arrows_dim_and_stop_at_either_end(cx: &mut gpui::TestAppContext) {
    commit_arrows_dim_and_stop_at_either_end(cx, false);
}

#[gpui::test]
fn indexed_history_commit_arrows_dim_and_stop_at_either_end(cx: &mut gpui::TestAppContext) {
    commit_arrows_dim_and_stop_at_either_end(cx, true);
}

#[gpui::test]
fn the_diff_badge_marks_and_selects_a_commit_other_than_the_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 4);
    fixture.open_diff_of(cx, 0);
    assert!(
        cx.debug_bounds("diff_unselected_commit_badge").is_none(),
        "no badge while the diff shows the selected commit"
    );

    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 1);
    assert!(
        cx.debug_bounds("diff_unselected_commit_badge").is_none(),
        "no badge while the diff waits to follow"
    );
    cx.update(|_, app| {
        fixture.root.update(app, |root, cx| {
            let mut state = (*root.store.snapshot()).clone();
            state.repos[0].history_state.pending_diff_follow = None;
            root.store.replace_snapshot_for_test(Arc::new(state));
            crate::view::test_support::sync_store_snapshot(root, cx);
        });
    });
    sync_view_with_store(cx, &fixture.root);

    fixture.click(cx, "diff_unselected_commit_badge");
    fixture.assert_commit(cx, 0);
    assert!(
        fixture.history_hidden(cx),
        "selecting the diff's commit keeps it open"
    );
    assert!(cx.debug_bounds("diff_unselected_commit_badge").is_none());
}

fn commit_steps_pass_over_working_tree_rows(cx: &mut gpui::TestAppContext, indexed: bool) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind, WorktreeDirtySummary};

    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let path = PathBuf::from("/tmp/history-step-linked-worktree");
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "README.md".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
    }]));
    repo.worktree_status_rev += 1;
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: path.clone(),
        head: Some(fixture.commits[2].id.clone()),
        branch: Some("linked".into()),
        detached: false,
        added: 1,
        modified: 0,
        deleted: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        line_stats: Default::default(),
    }]));
    repo.worktree_dirty_rev += 1;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));

    // Rows: working tree, commit 0, commit 1, linked worktree, commit 2.
    cx.simulate_keystrokes("alt-shift-up");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        fixture.selected(),
        Some(fixture.commits[0].id.clone()),
        "no commit above the newest one; the working tree row is not a commit"
    );
    cx.simulate_keystrokes("alt-shift-down alt-shift-down");
    fixture.assert_commit(cx, 2);
    assert_eq!(
        fixture.store.snapshot().repos[0]
            .history_state
            .worktree_selection,
        None,
        "the linked worktree row is passed over"
    );

    cx.simulate_keystrokes("up");
    wait_for_store(
        cx,
        &fixture.root,
        "plain Up still lands on the worktree row",
        || {
            fixture.store.snapshot().repos[0]
                .history_state
                .worktree_selection
                .as_ref()
                == Some(&path)
        },
    );
}

#[gpui::test]
fn cached_history_commit_steps_pass_over_working_tree_rows(cx: &mut gpui::TestAppContext) {
    commit_steps_pass_over_working_tree_rows(cx, false);
}

#[gpui::test]
fn indexed_history_commit_steps_pass_over_working_tree_rows(cx: &mut gpui::TestAppContext) {
    commit_steps_pass_over_working_tree_rows(cx, true);
}

#[gpui::test]
fn installing_the_index_wakes_the_commit_arrows(cx: &mut gpui::TestAppContext) {
    let (index, commits) = super::refresh::indexed_fixture(8);
    let (root, cx, mut state, store) =
        super::refresh::mount(cx, Arc::new(log_page(commits[..4].to_vec(), None)));
    state.repos[0].history_state.selected_commit = Some(commits[3].id.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &root, Arc::new(state.clone()));
    let arrows = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            root.read(app)
                .details_pane
                .read(app)
                .commit_step_availability
        })
    };
    wait_until(cx, "the last loaded row has no next commit", |cx| {
        arrows(cx) == (true, false)
    });

    install_index(&mut state, index.clone());
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &root, Arc::new(state));
    wait_until(cx, "the index reaches the commits past the page", |cx| {
        arrows(cx) == (true, true)
    });
}

impl NavigationFixture {
    fn content(
        &self,
        cx: &mut gpui::VisualTestContext,
    ) -> crate::view::panes::main::MainPaneContent {
        cx.update(|_, app| self.root.read(app).main_pane.read(app).active_content(app))
    }

    fn shown_diff(&self) -> Option<DiffTarget> {
        self.store.snapshot().repos[0]
            .diff_state
            .diff_target
            .clone()
    }
}

#[gpui::test]
fn the_split_keeps_history_above_the_open_diff(cx: &mut gpui::TestAppContext) {
    use crate::view::panes::main::MainPaneContent;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_split_below");
    assert_eq!(fixture.content(cx), MainPaneContent::Split);
    let history = cx.debug_bounds("main_split_history").expect("history band");
    let divider = cx.debug_bounds("main_split_divider").expect("divider");
    let diff = cx.debug_bounds("main_split_diff").expect("diff band");
    assert!(history.bottom() <= divider.top() && divider.bottom() <= diff.top());
    wait_until(cx, "history rows draw in the band", |cx| {
        cx.debug_bounds("history_row_2").is_some()
    });

    let opened = fixture.shown_diff();
    fixture.click(cx, "history_row_2");
    fixture.assert_commit(cx, 2);
    assert_eq!(fixture.content(cx), MainPaneContent::Split);
    assert!(
        fixture.shown_diff().is_some(),
        "clicking a commit keeps the diff open"
    );
    assert_ne!(opened, None);

    fixture.click(cx, "diff_close");
    assert_eq!(fixture.content(cx), MainPaneContent::History);
    assert!(cx.debug_bounds("main_split_divider").is_none());

    fixture.place_diff(cx, DiffPlacement::FullScreen);
    fixture.open_diff_of(cx, 1);
    assert_eq!(
        fixture.content(cx),
        MainPaneContent::Diff,
        "full screen again"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainStop {
    History,
    Diff,
    Other,
}

impl NavigationFixture {
    fn place_diff(&self, cx: &mut gpui::VisualTestContext, placement: DiffPlacement) {
        cx.update(|_, app| {
            self.root
                .update(app, |root, cx| root.set_diff_placement(placement, cx));
        });
        sync_view_with_store(cx, &self.root);
    }

    fn open_split_on(&self, cx: &mut gpui::VisualTestContext, index: usize) -> DiffTarget {
        self.open_split_at(cx, index, DiffPlacement::SplitBelow)
    }

    fn open_split_at(
        &self,
        cx: &mut gpui::VisualTestContext,
        index: usize,
        placement: DiffPlacement,
    ) -> DiffTarget {
        self.open_diff_of(cx, index);
        self.place_diff(cx, placement);
        assert_eq!(
            self.content(cx),
            crate::view::panes::main::MainPaneContent::Split
        );
        self.shown_diff().expect("the diff is open")
    }

    fn focus_stop(&self, cx: &mut gpui::VisualTestContext, stop: MainStop) {
        cx.update(|window, app| {
            let main = self.root.read(app).main_pane.read(app);
            let focus = match stop {
                MainStop::History => self.history.read(app).history_panel_focus_handle.clone(),
                MainStop::Diff => main.diff_renderer.read(app).diff_panel_focus_handle.clone(),
                MainStop::Other => unreachable!("no handle to focus"),
            };
            window.focus(&focus, app);
        });
        cx.run_until_parked();
    }

    fn focused_stop(&self, cx: &mut gpui::VisualTestContext) -> MainStop {
        cx.update(|window, app| {
            let main = self.root.read(app).main_pane.read(app);
            if self
                .history
                .read(app)
                .history_panel_focus_handle
                .contains_focused(window, app)
            {
                MainStop::History
            } else if main
                .diff_renderer
                .read(app)
                .diff_panel_focus_handle
                .contains_focused(window, app)
            {
                MainStop::Diff
            } else {
                MainStop::Other
            }
        })
    }

    fn navigate(
        &self,
        cx: &mut gpui::VisualTestContext,
        navigation: crate::view::review_navigation::ReviewNavigation,
    ) {
        cx.update(|window, app| {
            self.root
                .update(app, |root, cx| root.navigate_review(navigation, window, cx));
        });
        sync_view_with_store(cx, &self.root);
    }
}

/// F6 stops at History and then the diff, and Shift-F6 walks back.
#[gpui::test]
fn f6_stops_at_history_then_the_diff_in_the_split(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_on(cx, 0);
    fixture.focus_stop(cx, MainStop::History);

    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
    cx.simulate_keystrokes("shift-f6");
    cx.run_until_parked();
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
}

/// Going back to the graph, as Escape from the file list does, focuses
/// History and leaves the diff open beside it.
#[gpui::test]
fn going_to_the_graph_keeps_the_diff_in_the_split(cx: &mut gpui::TestAppContext) {
    use crate::view::review_navigation::ReviewNavigation;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    let opened = fixture.open_split_on(cx, 0);
    fixture.focus_stop(cx, MainStop::Diff);
    fixture.navigate(cx, ReviewNavigation::Graph);
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    assert_eq!(fixture.shown_diff(), Some(opened));
}

/// With no file to land on, the Files and Working copy moves fall back to
/// the first main stop: History in the split.
#[gpui::test]
fn review_fallbacks_land_on_history_in_the_split(cx: &mut gpui::TestAppContext) {
    use crate::view::review_navigation::ReviewNavigation;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_on(cx, 0);
    for navigation in [
        ReviewNavigation::Files { from_graph: true },
        ReviewNavigation::WorkingCopy,
    ] {
        fixture.focus_stop(cx, MainStop::Diff);
        fixture.navigate(cx, navigation);
        assert_eq!(fixture.focused_stop(cx), MainStop::History);
    }
}

/// Revealing a commit selects it in History beside the diff, which stays.
#[gpui::test]
fn reveal_keeps_the_diff_in_the_split(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_on(cx, 0);
    let commit = fixture.commits[3].id.clone();
    cx.update(|_, app| {
        let main = fixture.root.read(app).main_pane.clone();
        main.update(app, |main, cx| {
            main.reveal_history_commit(RepoId(1), commit, None, cx)
        });
    });
    sync_view_with_store(cx, &fixture.root);
    fixture.assert_commit(cx, 3);
    assert!(fixture.shown_diff().is_some(), "the diff stays open");
    assert_eq!(
        fixture.content(cx),
        crate::view::panes::main::MainPaneContent::Split
    );
}

/// Selecting the uncommitted-changes row keeps the commit's diff below.
#[gpui::test]
fn the_working_tree_row_keeps_the_diff_in_the_split(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let opened = fixture.open_split_on(cx, 0);
    cx.update(|_, app| {
        fixture.history.update(app, |history, cx| {
            history.select_working_tree_summary_row(RepoId(1), cx)
        });
    });
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(fixture.shown_diff(), Some(opened));
}

/// Cmd-F opens the search of the stop holding focus: History's find in
/// History, the diff's search in the diff.
#[gpui::test]
fn search_opens_in_the_split_stop_holding_focus(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_on(cx, 0);
    let history_find = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| fixture.history.read(app).history_find_is_open())
    };
    let diff_search = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            fixture
                .root
                .read(app)
                .diff_renderer
                .read(app)
                .diff_search_active
        })
    };

    fixture.focus_stop(cx, MainStop::Diff);
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    assert!(diff_search(cx) && !history_find(cx), "the diff's search");

    fixture.focus_stop(cx, MainStop::History);
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    assert!(history_find(cx), "History's find");
}

impl NavigationFixture {
    fn drawn(
        &self,
        cx: &mut gpui::VisualTestContext,
        selector: &'static str,
    ) -> Option<Bounds<Pixels>> {
        sync_view_with_store(cx, &self.root);
        cx.debug_bounds(selector)
    }
}

/// The focused log outlines its cursor row and no other selected row, and
/// drops the outline with its focus.
fn focused_history_outlines_only_its_cursor_row(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let row = |cx: &mut gpui::VisualTestContext, selector| {
        fixture
            .drawn(cx, selector)
            .unwrap_or_else(|| panic!("{selector} should render"))
    };
    assert_eq!(
        fixture.drawn(cx, "history_row_focus"),
        Some(row(cx, "history_row_0"))
    );

    cx.simulate_keystrokes("down down");
    fixture.assert_commit(cx, 2);
    assert_eq!(
        fixture.drawn(cx, "history_row_focus"),
        Some(row(cx, "history_row_2")),
        "the outline moves with the selection"
    );

    // A range up from row 2: three rows selected, the clicked one is the cursor.
    let first = row(cx, "history_row_0").center();
    cx.simulate_click(first, gpui::Modifiers::shift());
    wait_for_store(cx, &fixture.root, "range selected", || {
        fixture.store.snapshot().repos[0]
            .history_state
            .multi_selection
            .row_count()
            == 3
    });
    assert_eq!(
        fixture.drawn(cx, "history_row_focus"),
        Some(row(cx, "history_row_0")),
        "the last selected row drawn is not the cursor"
    );

    cx.update(|window, app| window.blur(app));
    assert_eq!(
        fixture.drawn(cx, "history_row_focus"),
        None,
        "no outline without focus"
    );
}

#[gpui::test]
fn cached_focused_history_outlines_only_its_cursor_row(cx: &mut gpui::TestAppContext) {
    focused_history_outlines_only_its_cursor_row(cx, false);
}

#[gpui::test]
fn indexed_focused_history_outlines_only_its_cursor_row(cx: &mut gpui::TestAppContext) {
    focused_history_outlines_only_its_cursor_row(cx, true);
}

/// The Uncommitted changes row takes the outline when the cursor is on it.
fn the_outline_follows_the_cursor_onto_the_working_tree_row(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind};

    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "README.md".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
    }]));
    repo.worktree_status_rev += 1;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));

    cx.simulate_keystrokes("up");
    wait_for_store(cx, &fixture.root, "working tree row selected", || {
        fixture.store.snapshot().repos[0]
            .history_state
            .selected_commit
            .is_none()
    });
    let summary = fixture.drawn(cx, "history_working_tree_summary_row");
    assert!(summary.is_some(), "the Uncommitted changes row is drawn");
    assert_eq!(fixture.drawn(cx, "history_row_focus"), summary);
}

#[gpui::test]
fn cached_outline_follows_the_cursor_onto_the_working_tree_row(cx: &mut gpui::TestAppContext) {
    the_outline_follows_the_cursor_onto_the_working_tree_row(cx, false);
}

#[gpui::test]
fn indexed_outline_follows_the_cursor_onto_the_working_tree_row(cx: &mut gpui::TestAppContext) {
    the_outline_follows_the_cursor_onto_the_working_tree_row(cx, true);
}

/// A linked worktree's row takes the outline when the cursor is on it.
fn the_outline_follows_the_cursor_onto_a_linked_worktree_row(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
) {
    use gitcomet_core::domain::WorktreeDirtySummary;

    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let path = PathBuf::from("/tmp/history-outline-linked-worktree");
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: path.clone(),
        head: Some(fixture.commits[1].id.clone()),
        branch: Some("linked".into()),
        detached: false,
        added: 1,
        modified: 0,
        deleted: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        line_stats: Default::default(),
    }]));
    repo.worktree_dirty_rev += 1;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));

    // Rows: commit 0, linked worktree, commit 1.
    cx.simulate_keystrokes("down");
    wait_for_store(cx, &fixture.root, "worktree row selected", || {
        fixture.store.snapshot().repos[0]
            .history_state
            .worktree_selection
            .as_ref()
            == Some(&path)
    });
    let outline = fixture
        .drawn(cx, "history_row_focus")
        .expect("the worktree row is outlined");
    let badge = fixture
        .drawn(cx, "history_worktree_badge_1")
        .expect("the worktree row's badge is drawn");
    let commit = fixture.drawn(cx, "history_row_0").expect("commit 0");
    assert!(outline.contains(&badge.center()));
    assert_eq!(outline.size, commit.size, "the outline spans the whole row");
}

#[gpui::test]
fn cached_outline_follows_the_cursor_onto_a_linked_worktree_row(cx: &mut gpui::TestAppContext) {
    the_outline_follows_the_cursor_onto_a_linked_worktree_row(cx, false);
}

#[gpui::test]
fn indexed_outline_follows_the_cursor_onto_a_linked_worktree_row(cx: &mut gpui::TestAppContext) {
    the_outline_follows_the_cursor_onto_a_linked_worktree_row(cx, true);
}

/// The header button opens the placement menu with the choice ticked,
/// stays lit while it is open, and gives focus back to the diff on Escape.
#[gpui::test]
fn the_diff_panel_button_opens_its_placement_menu(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    let menu = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let root = fixture.root.read(app);
            (
                root.popover_host.read(app).popover_kind_for_tests(),
                root.active_context_menu_invoker.clone(),
            )
        })
    };
    assert!(
        fixture.drawn(cx, "diff_placement_full_screen").is_some(),
        "the icon shows the default placement"
    );

    fixture.click(cx, "diff_placement");
    assert_eq!(
        menu(cx),
        (
            Some(PopoverKind::DiffPlacementMenu),
            Some("diff_placement".into())
        ),
        "the menu is open and its button lit"
    );
    for entry in [
        "context_menu_full_screen",
        "context_menu_split_above",
        "context_menu_split_below",
    ] {
        assert!(cx.debug_bounds(entry).is_some(), "{entry}");
    }

    cx.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(menu(cx), (None, None), "Escape closes the menu");
    assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
    assert!(
        fixture.shown_diff().is_some(),
        "Escape closed the menu, not the diff"
    );
}

/// Split above draws the diff over History, shows its icon, and keeps the
/// diff when a commit is clicked.
#[gpui::test]
fn split_above_puts_the_diff_over_history(cx: &mut gpui::TestAppContext) {
    use crate::view::panes::main::MainPaneContent;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    fixture.click(cx, "diff_placement");
    fixture.click(cx, "context_menu_split_above");
    assert!(
        cx.debug_bounds("context_menu_split_above").is_none(),
        "choosing closes the menu"
    );
    assert_eq!(fixture.content(cx), MainPaneContent::Split);
    let diff = cx.debug_bounds("main_split_diff").expect("diff band");
    let divider = cx.debug_bounds("main_split_divider").expect("divider");
    let history = cx.debug_bounds("main_split_history").expect("history band");
    assert!(diff.bottom() <= divider.top() && divider.bottom() <= history.top());
    assert!(fixture.drawn(cx, "diff_placement_split_above").is_some());

    wait_until(cx, "history rows draw in the band", |cx| {
        cx.debug_bounds("history_row_2").is_some()
    });
    fixture.click(cx, "history_row_2");
    fixture.assert_commit(cx, 2);
    assert!(
        fixture.shown_diff().is_some(),
        "clicking a commit keeps the diff open"
    );
}

/// F6 visits the split's panes in drawn order: the diff, then History.
#[gpui::test]
fn f6_stops_at_the_diff_then_history_in_split_above(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_at(cx, 0, DiffPlacement::SplitAbove);
    fixture.focus_stop(cx, MainStop::Diff);

    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    cx.simulate_keystrokes("shift-f6");
    cx.run_until_parked();
    assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
}

/// The review fallbacks land on History wherever the split draws it.
#[gpui::test]
fn review_fallbacks_land_on_history_in_split_above(cx: &mut gpui::TestAppContext) {
    use crate::view::review_navigation::ReviewNavigation;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_at(cx, 0, DiffPlacement::SplitAbove);
    for navigation in [
        ReviewNavigation::Files { from_graph: true },
        ReviewNavigation::WorkingCopy,
    ] {
        fixture.focus_stop(cx, MainStop::Diff);
        fixture.navigate(cx, navigation);
        assert_eq!(fixture.focused_stop(cx), MainStop::History);
    }
}

/// Each palette command sets its placement.
#[gpui::test]
fn the_diff_panel_commands_place_the_diff(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    for (command, placement) in [
        ("diff-panel-split-above", DiffPlacement::SplitAbove),
        ("diff-panel-split-below", DiffPlacement::SplitBelow),
        ("diff-panel-full-screen", DiffPlacement::FullScreen),
    ] {
        let placed = cx.update(|window, app| {
            fixture.root.update(app, |root, cx| {
                root.execute_command(command, Some(window), cx);
                root.main_pane.read(cx).diff_placement(cx)
            })
        });
        assert_eq!(placed, placement, "{command}");
    }
}
