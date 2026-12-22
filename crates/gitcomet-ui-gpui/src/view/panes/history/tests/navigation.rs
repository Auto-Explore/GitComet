use super::*;

mod external_diff;
mod side_panels;

struct NavigationFixture {
    root: Entity<GitCometView>,
    history: Entity<HistoryView>,
    diff: Entity<DiffRenderer>,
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
    let (history, diff) = cx.update(|_, app| {
        let main = root.read(app).main_pane.read(app);
        (main.history_view.clone(), main.diff_renderer.clone())
    });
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
            diff,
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

fn arrows_reveal_neighboring_rows(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 100);
    fixture.resize_to_rows(cx, 10.5);
    cx.simulate_keystrokes("down down down down down down down down down");
    fixture.assert_commit(cx, 9);
    assert_eq!(fixture.metrics(cx).0, 0.0, "row 9 is still fully visible");

    cx.simulate_keystrokes("down");
    fixture.assert_commit(cx, 10);
    fixture.assert_visible(cx, 10);
    fixture.assert_visible(cx, 13);
    let after_down = fixture.metrics(cx).0;
    cx.simulate_keystrokes("down");
    fixture.assert_commit(cx, 11);
    assert_eq!(fixture.metrics(cx).0, after_down);

    cx.simulate_keystrokes("up up up up up up");
    fixture.assert_commit(cx, 5);
    fixture.assert_visible(cx, 5);
    fixture.assert_visible(cx, 2);
    let after_up = fixture.metrics(cx).0;
    cx.simulate_keystrokes("up");
    fixture.assert_commit(cx, 4);
    assert_eq!(fixture.metrics(cx).0, after_up);
}

#[gpui::test]
fn cached_history_arrows_reveal_neighboring_rows(cx: &mut gpui::TestAppContext) {
    arrows_reveal_neighboring_rows(cx, false);
}

#[gpui::test]
fn indexed_history_arrows_reveal_neighboring_rows(cx: &mut gpui::TestAppContext) {
    arrows_reveal_neighboring_rows(cx, true);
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
        submodule: None,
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
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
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

/// With nothing selected, Down enters the list at its first row in both
/// modes. Indexed history stepped from row 0 and selected the second row.
fn down_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 100);
    let mut state = (*fixture.store.snapshot()).clone();
    state.repos[0].history_state.selected_commit = None;
    fixture
        .store
        .replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
    sync_view_with_store(cx, &fixture.root);
    cx.simulate_keystrokes("down");
    fixture.assert_commit(cx, 0);
}

#[gpui::test]
fn cached_history_down_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext) {
    down_without_selection_enters_at_the_first_row(cx, false);
}

#[gpui::test]
fn indexed_history_down_without_selection_enters_at_the_first_row(cx: &mut gpui::TestAppContext) {
    down_without_selection_enters_at_the_first_row(cx, true);
}

/// With "Uncommitted changes" shown and the selected commit not listed, a key
/// enters the list at the first commit in both modes. Indexed history entered
/// on the row above it for the page keys.
fn keys_without_a_listed_selection_enter_below_uncommitted_changes(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind};

    let (fixture, cx) = mount_navigation(cx, indexed, 100);
    for key in ["down", "pageup", "pagedown"] {
        let mut state = (*fixture.store.snapshot()).clone();
        let repo = &mut state.repos[0];
        repo.history_state.selected_commit = Some(CommitId("f".repeat(40).into()));
        repo.history_state.selected_commit_rev += 1;
        repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
            path: "README.md".into(),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]));
        repo.worktree_status_rev += 1;
        fixture
            .store
            .replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
        sync_view_with_store(cx, &fixture.root);
        cx.simulate_keystrokes(key);
        fixture.assert_commit(cx, 0);
    }
}

#[gpui::test]
fn cached_history_keys_without_a_listed_selection_enter_below_uncommitted_changes(
    cx: &mut gpui::TestAppContext,
) {
    keys_without_a_listed_selection_enter_below_uncommitted_changes(cx, false);
}

#[gpui::test]
fn indexed_history_keys_without_a_listed_selection_enter_below_uncommitted_changes(
    cx: &mut gpui::TestAppContext,
) {
    keys_without_a_listed_selection_enter_below_uncommitted_changes(cx, true);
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

fn prepare_commit_files(fixture: &NavigationFixture, cx: &mut gpui::VisualTestContext) {
    use gitcomet_core::domain::{
        CommitDetails, CommitFileChange, Diff, FileDiffText, FileStatusKind,
    };

    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    let id = fixture.commits[0].id.clone();
    let target = DiffTarget::commit(id.clone(), "a.rs".into());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id,
        message: "edit files".into(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: ["a.rs", "b.rs"]
            .map(|path| CommitFileChange::new(path.into(), FileStatusKind::Modified))
            .to_vec(),
    }));
    repo.history_state.commit_details_rev += 1;
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff = Loadable::Ready(Arc::new(Diff::from_unified(
        target,
        "--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old one\n+new one\n@@ -10 +10 @@\n-old two\n+new two\n",
    )));
    let old_text = "old one\n2\n3\n4\n5\n6\n7\n8\n9\nold two\n";
    repo.diff_state.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
        "a.rs".into(),
        Some(old_text.into()),
        Some(old_text.replace("old", "new")),
    ))));
    repo.diff_state.diff_file_rev += 1;
    repo.diff_state.diff_state_rev += 1;
    repo.diff_state.diff_rev += 1;
    let state = Arc::new(state);
    fixture.store.replace_snapshot_for_test(state.clone());
    set_history_view_state_for_tests(cx, &fixture.root, state);
    cx.update(|_, app| {
        fixture.root.update(app, |view, cx| {
            view.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        });
    });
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

    fn choose_panel_position(&self, cx: &mut gpui::VisualTestContext, selector: &'static str) {
        self.click(cx, "diff_action_menu");
        self.click(cx, "context_menu_panel_position");
        self.click(cx, selector);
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
            let focus = self.diff.read(app).diff_panel_focus_handle.clone();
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

impl NavigationFixture {
    /// Waits for the store to reduce every key's message, then reads the
    /// selection it holds.
    fn settled_selection(&self, cx: &mut gpui::VisualTestContext) -> Option<CommitId> {
        self.store
            .barrier_for_test()
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        sync_view_with_store(cx, &self.root);
        self.selected()
    }
}

/// A selected commit History does not list, as a filter or a reveal still
/// paging leaves it, has no row to step from. The commit steps read it as
/// no selection and jumped to the list's edge.
fn commit_steps_need_the_selection_listed(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let unlisted = CommitId("f".repeat(40).into());
    let select_unlisted = |cx: &mut gpui::VisualTestContext| {
        let mut state = (*fixture.store.snapshot()).clone();
        let history = &mut state.repos[0].history_state;
        history.selected_commit = Some(unlisted.clone());
        history.selected_commit_rev += 1;
        fixture
            .store
            .replace_snapshot_for_test(Arc::new(state.clone()));
        set_history_view_state_for_tests(cx, &fixture.root, Arc::new(state));
    };

    select_unlisted(cx);
    let buttons = fixture.step_buttons(cx);
    let after_keys = ["alt-shift-down", "alt-shift-up"].map(|key| {
        select_unlisted(cx);
        cx.simulate_keystrokes(key);
        fixture.settled_selection(cx)
    });
    assert_eq!(
        (buttons, after_keys),
        ((false, false), [Some(unlisted.clone()), Some(unlisted)]),
        "no commit step from a commit History does not list"
    );
}

#[gpui::test]
fn cached_history_commit_steps_need_the_selection_listed(cx: &mut gpui::TestAppContext) {
    commit_steps_need_the_selection_listed(cx, false);
}

#[gpui::test]
fn indexed_history_commit_steps_need_the_selection_listed(cx: &mut gpui::TestAppContext) {
    commit_steps_need_the_selection_listed(cx, true);
}

fn select_unlisted_diff_commit(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    let unlisted = CommitId("f".repeat(40).into());
    let target = DiffTarget::commit(unlisted.clone(), PathBuf::from("a.rs"));
    fixture.place_diff(cx, DiffPlacement::SplitBelow);
    fixture.store.dispatch(Msg::SelectDiff {
        repo_id: RepoId(1),
        target: target.clone(),
    });
    wait_for_store(cx, &fixture.root, "diff of an unlisted commit", || {
        fixture.shown_diff().as_ref() == Some(&target)
    });
    assert_ne!(fixture.selected().as_ref(), Some(&unlisted));
    fixture.click(cx, "diff_unselected_commit_badge");
    assert_eq!(fixture.settled_selection(cx), Some(unlisted));
    assert_eq!(fixture.shown_diff(), Some(target));
    assert!(cx.debug_bounds("diff_unselected_commit_badge").is_none());
}

#[gpui::test]
fn the_badge_selects_a_commit_outside_the_paged_log(cx: &mut gpui::TestAppContext) {
    select_unlisted_diff_commit(cx, false);
}

#[gpui::test]
fn the_badge_selects_a_commit_outside_the_history_index(cx: &mut gpui::TestAppContext) {
    select_unlisted_diff_commit(cx, true);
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
    let mut state = (*fixture.store.snapshot()).clone();
    state.repos[0].history_state.pending_diff_follow = None;
    fixture.store.replace_snapshot_for_test(Arc::new(state));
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
        submodule: None,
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
    fixture.choose_panel_position(cx, "context_menu_split_below");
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
    wait_for_store(cx, &fixture.root, "diff closed", || {
        fixture.shown_diff().is_none()
    });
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

/// Where the diff panel ends reads clearer than the rule under its header.
/// The bottom bar's rule is the kit's to test.
#[gpui::test]
fn the_diff_panel_edges_are_clearer_than_its_header_rule(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::{color_close, painted_control_quads, painted_fills_inside};

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_split_on(cx, 0);
    let theme = cx.update(|_, app| AppTheme::current(app));
    let (edge, rule) = (theme.colors.stroke.default, theme.colors.stroke.subtle);
    assert_ne!(edge, rule, "the theme tells the two apart");
    let drawn_as_edge = |cx: &mut gpui::VisualTestContext, divider: &'static str| {
        painted_fills_inside(cx, divider)
            .iter()
            .any(|fill| color_close(*fill, edge))
    };
    // The header's only border is the rule under it.
    let header_rule = painted_control_quads(cx, "diff_file_header")
        .iter()
        .any(|(_, border)| *border == rule.into());
    let lines = [
        (
            "main_split_divider",
            drawn_as_edge(cx, "main_split_divider"),
        ),
        (
            "pane_resize_details",
            drawn_as_edge(cx, "pane_resize_details"),
        ),
        ("diff_file_header", header_rule),
    ];
    let wrong: Vec<&str> = lines
        .iter()
        .filter(|(_, right)| !right)
        .map(|(line, _)| *line)
        .collect();
    assert!(
        wrong.is_empty(),
        "edges take the card border's colour and the header rule the subtle one; wrong: {wrong:?}"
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
            let focus = match stop {
                MainStop::History => self.history.read(app).history_panel_focus_handle.clone(),
                MainStop::Diff => self.diff.read(app).diff_panel_focus_handle.clone(),
                MainStop::Other => unreachable!("no handle to focus"),
            };
            window.focus(&focus, app);
        });
        cx.run_until_parked();
    }

    fn focused_stop(&self, cx: &mut gpui::VisualTestContext) -> MainStop {
        cx.update(|window, app| {
            if self
                .history
                .read(app)
                .history_panel_focus_handle
                .contains_focused(window, app)
            {
                MainStop::History
            } else if self
                .diff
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
    fixture.navigate(cx, ReviewNavigation::Graph { close_diff: true });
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

#[gpui::test]
fn a_new_paged_selection_cancels_the_old_reveal_before_a_row_arrives(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    cx.update(|_, app| {
        fixture.history.update(app, |history, cx| {
            history.pending_history_reveal = Some(PendingHistoryReveal {
                repo_id: RepoId(1),
                commit_id: fixture.commits[4].id.clone(),
                fallback_scope: None,
                hidden_by: None,
                target: HistoryRevealTarget::Commit,
                store_request: None,
            });
            history.history_select_adjacent_commit(1, cx);
            history.drive_pending_history_reveal(cx);
            assert!(history.pending_history_reveal.is_none());
        });
    });
    assert_eq!(
        fixture.settled_selection(cx),
        Some(fixture.commits[1].id.clone())
    );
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
    wait_for_store(cx, &fixture.root, "working tree selected", || {
        fixture.selected().is_none()
    });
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
        cx.update(|_, app| fixture.diff.read(app).diff_search_active)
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
        submodule: None,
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

#[gpui::test]
fn the_diff_cog_opens_panel_position_and_escape_returns_to_the_diff(cx: &mut gpui::TestAppContext) {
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
    assert!(fixture.drawn(cx, "diff_placement").is_none());
    fixture.click(cx, "diff_action_menu");
    assert!(cx.debug_bounds("context_menu_full_screen").is_none());
    fixture.click(cx, "context_menu_panel_position");
    assert_eq!(
        menu(cx),
        (Some(PopoverKind::DiffMenu), Some("diff_action_menu".into()))
    );
    for entry in [
        "context_menu_full_screen",
        "context_menu_split_above",
        "context_menu_split_below",
        "context_menu_split_left",
        "context_menu_split_right",
        "context_menu_left_edge",
        "context_menu_right_edge",
        "context_menu_external_window",
    ] {
        assert!(cx.debug_bounds(entry).is_some(), "{entry}");
    }

    cx.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert!(cx.debug_bounds("context_menu_full_screen").is_none());
    assert!(cx.debug_bounds("context_menu_panel_position").is_some());
    cx.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(menu(cx), (None, None));
    assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
    assert!(fixture.shown_diff().is_some());
}

#[gpui::test]
fn split_above_puts_the_diff_over_history(cx: &mut gpui::TestAppContext) {
    use crate::view::panes::main::MainPaneContent;

    let (fixture, cx) = mount_navigation(cx, false, 6);
    fixture.open_diff_of(cx, 0);
    fixture.choose_panel_position(cx, "context_menu_split_above");
    assert!(
        cx.debug_bounds("context_menu_split_above").is_none(),
        "choosing closes the menu"
    );
    assert_eq!(fixture.content(cx), MainPaneContent::Split);
    let diff = cx.debug_bounds("main_split_diff").expect("diff band");
    let divider = cx.debug_bounds("main_split_divider").expect("divider");
    let history = cx.debug_bounds("main_split_history").expect("history band");
    assert!(diff.bottom() <= divider.top() && divider.bottom() <= history.top());
    assert_eq!(
        cx.update(|_, app| fixture.diff.read(app).placement()),
        DiffPlacement::SplitAbove
    );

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
        (
            "diff-panel-split-left",
            DiffPlacement::Side(gitcomet_state::session::SidePanelPlacement::SplitLeft),
        ),
        (
            "diff-panel-split-right",
            DiffPlacement::Side(gitcomet_state::session::SidePanelPlacement::SplitRight),
        ),
        (
            "diff-panel-left-edge",
            DiffPlacement::Side(gitcomet_state::session::SidePanelPlacement::LeftEdge),
        ),
        (
            "diff-panel-right-edge",
            DiffPlacement::Side(gitcomet_state::session::SidePanelPlacement::RightEdge),
        ),
        ("diff-panel-external-window", DiffPlacement::ExternalWindow),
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

/// Commit stepping reads the active repository's rows. A diff that hides
/// History also keeps it from installing them, so after another
/// repository's History was the last one drawn, the steps install their own.
fn commit_steps_work_after_another_repository_was_shown(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
) {
    let (fixture, cx) = mount_navigation(cx, indexed, 6);
    fixture.open_diff_of(cx, 0);
    let activate = |cx: &mut gpui::VisualTestContext, repo: RepoId| {
        let mut state = (*fixture.store.snapshot()).clone();
        if state.repos.len() == 1 {
            let mut other = state.repos[0].clone();
            other.id = RepoId(2);
            other.diff_state.diff_target = None;
            other.history_state.indexed = Default::default();
            other.history_state.selected_commit = None;
            other.history_state.log = Loadable::Ready(Arc::new(log_page(
                vec![commit("o1", &["o0"], "other"), commit("o0", &[], "root")],
                None,
            )));
            other.history_state.log_rev += 1;
            state.repos.push(other);
        }
        state.active_repo = Some(repo);
        fixture.store.replace_snapshot_for_test(Arc::new(state));
        sync_view_with_store(cx, &fixture.root);
    };
    activate(cx, RepoId(2));
    assert!(
        !fixture.history_hidden(cx),
        "the other repository's History"
    );
    activate(cx, RepoId(1));
    assert!(
        fixture.history_hidden(cx),
        "back behind the first one's diff"
    );

    wait_until(cx, "the steps know the first repository's rows", |cx| {
        fixture.step_buttons(cx) == (false, true)
    });
    fixture.click(cx, "commit_details_next_commit");
    fixture.assert_commit(cx, 1);
}

#[gpui::test]
fn cached_commit_steps_work_after_another_repository_was_shown(cx: &mut gpui::TestAppContext) {
    commit_steps_work_after_another_repository_was_shown(cx, false);
}

#[gpui::test]
fn indexed_commit_steps_work_after_another_repository_was_shown(cx: &mut gpui::TestAppContext) {
    commit_steps_work_after_another_repository_was_shown(cx, true);
}

fn at_last_loaded_commit(
    cx: &mut gpui::TestAppContext,
) -> (
    NavigationFixture,
    &mut gpui::VisualTestContext,
    tempfile::TempDir,
    Arc<dyn GitRepository>,
) {
    use gitcomet_core::services::{CancellationToken, HistoryReadRequest, HistoryReadResult};
    use gitcomet_core::test_support::git_fixture::{
        LinearCommit, git_command, import_linear_history,
    };

    let dir = tempfile::tempdir().unwrap();
    assert!(
        git_command()
            .current_dir(dir.path())
            .args(["init", "-q", "-b", "main"])
            .status()
            .unwrap()
            .success()
    );
    import_linear_history(
        git_command().current_dir(dir.path()),
        "main",
        (0..6)
            .zip(["zero", "one", "two", "three", "four", "five"])
            .map(|(row, contents)| LinearCommit {
                author: "Test <test@example.com>",
                timestamp: 1_600_000_000 + row,
                message: "commit",
                path: "a.rs",
                contents,
            }),
    );
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let token = CancellationToken::new();
    let HistoryReadResult::Page {
        page: first,
        snapshot,
    } = backend
        .read_history(
            &LogScope::AllBranches.into(),
            None,
            &Default::default(),
            &HistoryReadRequest::Page {
                limit: 4,
                cursor: None,
                snapshot: None,
            },
            &token,
            &mut |_| {},
        )
        .unwrap()
    else {
        panic!("first page of the log")
    };
    assert!(first.next_cursor.is_some());
    let (mut fixture, cx) = mount_navigation(cx, false, 4);
    fixture.commits = backend
        .log_all_branches_page(6, None, &token)
        .unwrap()
        .commits
        .clone();
    fixture.open_diff_of(cx, 3);
    let mut state = (*fixture.store.snapshot()).clone();
    state.repos[0].spec = backend.spec().clone();
    let repo = &mut state.repos[0];
    let history = &mut repo.history_state;
    history.log = Loadable::Ready(first);
    history.log_snapshot.clone_from(&snapshot);
    history.indexed.requested = snapshot;
    history.indexed.epoch = repo.load_epoch;
    history.log_rev += 1;
    history.selected_commit = Some(fixture.commits[3].id.clone());
    history.selected_commit_rev += 1;
    fixture
        .store
        .insert_repo_for_test(RepoId(1), Arc::clone(&backend));
    fixture.store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, &fixture.root);

    wait_until(cx, "the next step stays available", |cx| {
        fixture.step_buttons(cx).1
    });
    let snapshot = fixture.store.snapshot();
    assert!(
        matches!(&snapshot.repos[0].history_state.log, Loadable::Ready(page) if page.commits.len() == 4)
    );
    assert!(!snapshot.repos[0].loads_in_flight.log_in_flight());
    fixture.focus_diff(cx);
    (fixture, cx, dir, backend)
}

#[gpui::test]
fn one_commit_step_selects_the_first_commit_on_the_next_page(cx: &mut gpui::TestAppContext) {
    let (fixture, cx, _dir, _) = at_last_loaded_commit(cx);
    cx.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 4);
    cx.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 5);
    assert_eq!(fixture.step_buttons(cx), (true, false));
}

#[gpui::test]
fn a_commit_step_waits_for_the_appended_rows_to_be_installed(cx: &mut gpui::TestAppContext) {
    let (fixture, cx, _dir, _) = at_last_loaded_commit(cx);
    cx.update(|_, app| {
        fixture
            .history
            .read(app)
            .scroll_interaction
            .borrow_mut()
            .dragging = true;
    });
    fixture
        .store
        .dispatch(Msg::LoadMoreHistory { repo_id: RepoId(1) });
    wait_for_store(
        cx,
        &fixture.root,
        "page appended behind the drawn rows",
        || matches!(&fixture.store.snapshot().repos[0].history_state.log, Loadable::Ready(page) if page.commits.len() == 6),
    );
    assert!(fixture.step_buttons(cx).1);
    cx.simulate_keystrokes("alt-shift-down");
    cx.update(|_, app| {
        fixture.history.update(app, |history, cx| {
            history.scroll_interaction.borrow_mut().dragging = false;
            cx.notify();
        });
    });
    fixture.assert_commit(cx, 4);
}

fn step_while_the_index_builds(cx: &mut gpui::TestAppContext, publish_index: bool) {
    let (fixture, cx, _dir, backend) = at_last_loaded_commit(cx);
    let mut state = (*fixture.store.snapshot()).clone();
    let history = &mut state.repos[0].history_state;
    history.indexed.loading = true;
    history.indexed.status_rev += 1;
    fixture.store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, &fixture.root);
    assert!(fixture.step_buttons(cx).1);
    cx.simulate_keystrokes("alt-shift-down");

    let mut state = (*fixture.store.snapshot()).clone();
    state.repos[0].history_state.indexed.loading = false;
    state.repos[0].history_state.indexed.status_rev += 1;
    if publish_index {
        let index = backend
            .build_history_index(
                &LogScope::AllBranches.into(),
                None,
                &Default::default(),
                &gitcomet_core::services::CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
        install_index(&mut state, index);
    }
    fixture.store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, &fixture.root);
    fixture.assert_commit(cx, 4);
    let state = fixture.store.snapshot();
    let expected_page_len = if publish_index { 4 } else { 6 };
    assert!(
        matches!(&state.repos[0].history_state.log, Loadable::Ready(page) if page.commits.len() == expected_page_len)
    );
}

#[gpui::test]
fn a_commit_step_at_the_page_edge_waits_for_the_index(cx: &mut gpui::TestAppContext) {
    step_while_the_index_builds(cx, true);
}

#[gpui::test]
fn a_commit_step_reads_the_next_page_when_the_index_is_unavailable(cx: &mut gpui::TestAppContext) {
    step_while_the_index_builds(cx, false);
}

#[gpui::test]
fn a_newer_commit_step_wins_while_the_next_page_loads(cx: &mut gpui::TestAppContext) {
    let (fixture, cx, _dir, _) = at_last_loaded_commit(cx);
    cx.simulate_keystrokes("alt-shift-down alt-shift-up");
    wait_for_older_page(cx, &fixture);
    fixture.assert_commit(cx, 2);
}

fn wait_for_older_page(cx: &mut gpui::VisualTestContext, fixture: &NavigationFixture) {
    wait_until(cx, "older commits available to navigation", |cx| {
        sync_view_with_store(cx, &fixture.root);
        cx.update(|_, app| {
            let history = fixture.history.read(app);
            history.indexed.presentation.is_some()
                || history
                    .current_paged_log()
                    .is_some_and(|(_, page)| page.commits.len() == 6)
        })
    });
    fixture
        .store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
}

#[gpui::test]
fn a_failed_page_load_cancels_the_commit_step(cx: &mut gpui::TestAppContext) {
    let (fixture, cx, dir, backend) = at_last_loaded_commit(cx);
    let repo_id = RepoId(1);
    fixture.store.insert_repo_for_test(
        repo_id,
        Arc::new(gitcomet_core::test_support::UnconfiguredRepository::new(
            dir.path(),
        )),
    );
    let before = fixture.store.snapshot().repos[0].history_state.log_rev;
    cx.simulate_keystrokes("alt-shift-down");
    wait_for_store(cx, &fixture.root, "page load failed", || {
        let state = fixture.store.snapshot();
        let repo = &state.repos[0];
        repo.history_state.log_rev != before && !repo.loads_in_flight.log_in_flight()
    });
    fixture.store.insert_repo_for_test(repo_id, backend);
    fixture.store.dispatch(Msg::LoadMoreHistory { repo_id });
    wait_for_older_page(cx, &fixture);
    fixture.assert_commit(cx, 3);
}
