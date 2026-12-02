//! The diff stream in the main pane.

use super::shortcuts::{app_state_with_active_repo, apply_state, wait_until};
use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_state::model::{DiffSelectionMode, Loadable, RepoId, StreamScope};

/// A repository whose unstaged files are `paths`, shown as a stream from `selected`.
fn stream_state(paths: &[String], selected: &str) -> Arc<AppState> {
    let mut repo = opening_repo_state(RepoId(7101), Path::new("/tmp/gitcomet_stream_view"));
    repo.open = Loadable::Ready(());
    repo.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: FileStatusKind::Modified,
                        conflict: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        selected.into(),
        DiffArea::Unstaged,
    ));
    repo.diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Unstaged,
    });
    let mut state = (*app_state_with_active_repo(repo)).clone();
    state.diff_selection_mode = DiffSelectionMode::Stream;
    Arc::new(state)
}

#[gpui::test]
fn the_stream_stacks_the_list_and_loads_only_the_files_near_the_viewport(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();

    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    assert!(
        cx.debug_bounds("diff_stream").is_some(),
        "the main pane shows the stream"
    );
    let (keys, loaded) = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        (stream.section_keys(), stream.loaded_sections())
    });
    assert_eq!(
        keys,
        paths
            .iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(loaded.first().map(|(ix, _)| *ix), Some(0));
    assert!(
        loaded.len() < paths.len(),
        "only the files near the viewport load: {loaded:?}"
    );
    let sessions = cx.update(|_, app| {
        let state = view.read(app).store.snapshot();
        state.repos[0]
            .diff_sessions
            .keys()
            .copied()
            .collect::<Vec<_>>()
    });
    for (_, session) in &loaded {
        assert!(
            sessions.contains(session),
            "a loaded section reads its own session"
        );
    }
    assert_eq!(sessions.len(), loaded.len());
}

#[gpui::test]
fn turning_the_stream_off_closes_its_sessions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..10).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let sessions = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| view.read(app).store.snapshot().repos[0].diff_sessions.len())
    };
    assert!(sessions(cx) > 0, "the stream opened sessions");

    // The store's own state, so the sessions it opened are still in it.
    let mut off = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    off.diff_selection_mode = DiffSelectionMode::Single;
    off.repos[0].diff_state.stream_scope = None;
    apply_state(cx, &view, Arc::new(off));
    draw_and_drain_test_window(cx);

    assert_eq!(sessions(cx), 0, "every stream session is closed");
}

#[gpui::test]
fn the_menu_toggle_turns_the_stream_on_and_remembers_it(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..3).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut single = (*stream_state(&paths, "file_00.rs")).clone();
    single.diff_selection_mode = DiffSelectionMode::Single;
    apply_state(cx, &view, Arc::new(single));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_activate_action(
                    ContextMenuAction::SetDiffStream { on: true },
                    window,
                    cx,
                );
            });
        });
    });
    wait_until(cx, "the store streams the diff", |cx| {
        cx.update(|_, app| {
            view.read(app).store.snapshot().diff_selection_mode == DiffSelectionMode::Stream
        })
    });

    let remembered = cx.update(|_, app| view.read(app).ui_model.read(app).preferences.diff.stream);
    assert!(
        remembered,
        "the toggle is saved with the window's preferences"
    );
}
