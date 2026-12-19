//! Which file the stream's selection is on, and which list it walks.

use super::*;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, CommitId};
use std::path::PathBuf;

/// `paths` as modified unstaged files, `special` with its own kind.
fn unstaged_with(
    paths: &[String],
    special: &str,
    kind: FileStatusKind,
) -> Loadable<Arc<RepoStatus>> {
    Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: if path == special {
                            kind
                        } else {
                            FileStatusKind::Modified
                        },
                        conflict: None,
                        submodule: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    )
}

/// The status without `gone`.
fn status_without(state: &AppState, gone: &str) -> Loadable<Arc<RepoStatus>> {
    let Loadable::Ready(status) = &state.repos[0].status else {
        panic!("the stream's repository has a status");
    };
    let status = RepoStatus::clone(status);
    Loadable::Ready(
        RepoStatus {
            unstaged: Arc::new(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.path != Path::new(gone))
                    .cloned()
                    .collect(),
            ),
            ..status
        }
        .into(),
    )
}

/// A commit whose files are `paths`, shown as a stream from `selected`.
pub(super) fn commit_stream_state(paths: &[String], selected: &str) -> Arc<AppState> {
    let commit = CommitId("c0ffee".into());
    let mut repo = opening_repo_state(RepoId(7101), Path::new("/tmp/gitcomet_stream_view"));
    repo.open = Loadable::Ready(());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit.clone(),
        message: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: paths
            .iter()
            .map(|path| CommitFileChange::new(path.into(), FileStatusKind::Modified))
            .collect(),
    }));
    repo.diff_state.diff_target = Some(DiffTarget::commit(commit.clone(), selected.into()));
    repo.diff_state.stream_scope = Some(StreamScope::Commit { commit_id: commit });
    let mut state = (*app_state_with_active_repo(repo)).clone();
    state.diff_selection_mode = DiffSelectionMode::Stream;
    Arc::new(state)
}

#[gpui::test]
fn filtering_commit_files_updates_the_stream_without_a_store_change(cx: &mut gpui::TestAppContext) {
    use crate::view::rows::CommitFileFilter;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths = ["a.rs".to_string(), "b.rs".to_string()];
    let mut state = commit_stream_state(&paths, "a.rs");
    let Loadable::Ready(details) = &mut Arc::make_mut(&mut state).repos[0]
        .history_state
        .commit_details
    else {
        unreachable!();
    };
    Arc::make_mut(details).files[1].kind = FileStatusKind::Added;
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    for (filter, expected) in [
        (CommitFileFilter::Added, vec!["b.rs"]),
        (CommitFileFilter::Removed, vec![]),
        (CommitFileFilter::All, vec!["a.rs", "b.rs"]),
    ] {
        cx.update(|_, app| {
            let details = view.read(app).details_pane.clone();
            details.update(app, |pane, cx| pane.set_commit_file_filter(filter, cx));
        });
        draw_and_drain_test_window(cx);
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            assert_eq!(
                stream.section_keys(),
                expected.into_iter().map(PathBuf::from).collect::<Vec<_>>()
            );
        });
    }
}

/// Scrolling onto a conflict's card must not leave the file viewed before it
/// selected: the bar's Stage would act on a file that is no longer on screen.
#[gpui::test]
fn a_viewed_conflict_card_leaves_the_bar_no_file_to_act_on(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut state = (*stream_state(&paths, "file_00.rs")).clone();
    state.repos[0].status = unstaged_with(&paths, "file_05.rs", FileStatusKind::Conflicted);
    // What the store's own status setter records beside the list.
    state.repos[0].has_unstaged_conflicts = true;
    apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    assert_eq!(
        selected_path(cx, &view).as_deref(),
        Some(Path::new("file_00.rs"))
    );

    scroll_stream_to(cx, &view, tops[5] + gpui::px(4.0));
    wait_for_viewed_file(
        cx,
        &view,
        None,
        None,
        "the card's file to clear the selection",
    );
    let state = cx.update(|_, app| view.read(app).store.snapshot());
    assert!(
        state.repos[0].diff_state.stream_scope.is_some(),
        "the stream stays open over the card"
    );
    assert!(
        cx.debug_bounds("diff_stream").is_some(),
        "and is still drawn"
    );

    // On to a plain file: it is selected as viewed again.
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[6] + gpui::px(4.0));
    wait_for_viewed_file(
        cx,
        &view,
        Some(Path::new("file_06.rs")),
        None,
        "the next file to be selected",
    );
}

fn submodule(path: &str) -> gitcomet_core::domain::Submodule {
    gitcomet_core::domain::Submodule {
        path: path.into(),
        recorded_head: CommitId("1111111".into()),
        checked_out_head: None,
        status: gitcomet_core::domain::SubmoduleStatus::HeadMismatch,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }
}

#[gpui::test]
fn the_viewed_file_becoming_a_card_and_back_updates_file_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths = ["a.rs".to_string()];
    apply_state(cx, &view, stream_state(&paths, "a.rs"));
    draw_and_drain_test_window(cx);
    let renderer = diff_renderer(cx, &view);
    for (kind, is_submodule) in [
        (FileStatusKind::Conflicted, false),
        (FileStatusKind::Modified, false),
        (FileStatusKind::Modified, true),
        (FileStatusKind::Modified, false),
    ] {
        let mut state = cx.update(|_, app| (*view.read(app).store.snapshot()).clone());
        let repo = &mut state.repos[0];
        let card = kind == FileStatusKind::Conflicted || is_submodule;
        repo.submodules = if is_submodule {
            Loadable::Ready(vec![submodule("a.rs")].into())
        } else {
            Loadable::Ready(Default::default())
        };
        repo.status = unstaged_with(&paths, "a.rs", kind);
        repo.status_rev += 1;
        if let Loadable::Ready(status) = &repo.status {
            repo.worktree_status = Loadable::Ready(status.unstaged.clone());
            repo.worktree_status_rev += 1;
        }
        repo.has_unstaged_conflicts = kind == FileStatusKind::Conflicted;
        apply_state(cx, &view, Arc::new(state));
        draw_and_drain_test_window(cx);
        assert_eq!(cx.debug_bounds("diff_stream_card").is_some(), card);
        if card {
            cx.update(|_, app| {
                assert!(
                    renderer
                        .update(app, |pane, cx| pane.stage_action(RepoId(7101), cx))
                        .is_none()
                );
            });
        }
        let expected = (!card).then(|| Path::new("a.rs"));
        wait_for_viewed_file(
            cx,
            &view,
            expected,
            None,
            &format!("selection after status became {kind:?}, submodule {is_submodule}"),
        );
        cx.update(|_, app| {
            assert!(
                view.read(app).store.snapshot().repos[0]
                    .conflict_state
                    .conflict_file_path
                    .is_none()
            );
            let action = renderer.update(app, |pane, cx| pane.stage_action(RepoId(7101), cx));
            assert_eq!(action.is_none(), card);
        });
    }
}

#[gpui::test]
fn file_keys_step_through_a_card_without_selecting_it(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<_> = (0..20).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut state = (*stream_state(&paths, &paths[0])).clone();
    state.repos[0].status = unstaged_with(&paths, &paths[1], FileStatusKind::Conflicted);
    state.repos[0].has_unstaged_conflicts = true;
    apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);
    focus_diff_panel(cx, &view);
    let renderer = diff_renderer(cx, &view);
    for (key, index) in [("f4", 1), ("f4", 2), ("f1", 1), ("f1", 0)] {
        press_key(cx, key);
        let target = (index != 1).then(|| Path::new(&paths[index]));
        wait_for_viewed_file(
            cx,
            &view,
            target,
            Some(index),
            "the file key to move to the next heading",
        );
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                let nav = pane.diff_bar_nav(Some(RepoId(7101)), cx).unwrap();
                assert_eq!(nav.position, Some((index, paths.len())));
                assert_eq!(pane.stage_action(RepoId(7101), cx).is_none(), index == 1);
            });
        });
    }
}

fn wait_for_stream_to_close(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) {
    wait_until(cx, "the stream to close", |cx| {
        sync_store_snapshot(cx, view);
        cx.update(|_, app| {
            view.read(app).state.repos[0]
                .diff_state
                .stream_scope
                .is_none()
        }) && cx.debug_bounds("diff_stream").is_none()
    });
}

#[gpui::test]
fn attaching_to_an_already_empty_status_list_closes_the_stream(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let mut state = stream_state(&[], "gone.rs");
    Arc::make_mut(&mut state).repos[0].diff_state.diff_target = None;
    apply_state(cx, &view, state);
    wait_for_stream_to_close(cx, &view);
}

fn conflict_card_state() -> Arc<AppState> {
    let paths = ["a.rs".to_string()];
    let mut state = (*stream_state(&paths, "a.rs")).clone();
    let repo = &mut state.repos[0];
    repo.diff_state.diff_target = None;
    repo.status = unstaged_with(&paths, "a.rs", FileStatusKind::Conflicted);
    repo.has_unstaged_conflicts = true;
    Arc::new(state)
}

#[gpui::test]
fn a_stream_card_without_a_selected_file_follows_diff_placement(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffPlacement;
    use crate::view::panes::main::MainPaneContent;
    use gitcomet_extension_api::SidePanelPlacement;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(gpui::px(2300.), gpui::px(900.)));
    apply_state(cx, &view, conflict_card_state());
    draw_and_drain_test_window(cx);
    for (placement, expected) in [
        (DiffPlacement::SplitBelow, MainPaneContent::Split),
        (
            DiffPlacement::Side(SidePanelPlacement::RightEdge),
            MainPaneContent::Split,
        ),
        (DiffPlacement::ExternalWindow, MainPaneContent::History),
        (DiffPlacement::FullScreen, MainPaneContent::Diff),
    ] {
        cx.update(|_, app| {
            view.update(app, |view, cx| view.set_diff_placement(placement, cx));
        });
        draw_and_drain_test_window(cx);
        let external = cx.update(|_, app| {
            let main = view.read(app).main_pane.read(app);
            assert_eq!(main.active_content(app), expected, "{placement:?}");
            main.external_diff_window()
        });
        assert_eq!(
            external.is_some(),
            placement == DiffPlacement::ExternalWindow
        );
        if let Some(window) = external {
            let mut external = gpui::VisualTestContext::from_window(window, cx);
            draw_and_drain_test_window(&mut external);
            assert!(external.debug_bounds("diff_stream_card").is_some());
        } else {
            assert!(
                cx.debug_bounds("diff_stream_card").is_some(),
                "{placement:?}"
            );
        }
        assert!(selected_path(cx, &view).is_none());
    }
}

#[gpui::test]
fn switching_to_single_file_on_a_card_removes_the_stream(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    apply_state(cx, &view, conflict_card_state());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_stream_card").is_some());
    assert!(selected_path(cx, &view).is_none());

    store.dispatch(gitcomet_state::diff_session::DiffStreamMsg::SetMode {
        mode: DiffSelectionMode::Single,
    });
    wait_for_stream_to_close(cx, &view);
}

/// A file selected from the status list is held as the selection until the
/// user scrolls. Staged from the bar without a click or scroll in the
/// stream, it leaves; the hold must go with it, or the file that takes its
/// place is on screen with nothing selected and the next Stage has no target.
#[gpui::test]
fn the_file_replacing_a_held_selection_is_selected(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);

    // file_00 is staged: it leaves the list and the selection is cleared.
    let mut staged = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    staged.repos[0].status = status_without(&staged, "file_00.rs");
    staged.repos[0].diff_state.diff_target = None;
    apply_state(cx, &view, Arc::new(staged));

    wait_until(cx, "the file now in its place to be selected", |cx| {
        sync_store_snapshot(cx, &view);
        selected_path(cx, &view).as_deref() == Some(Path::new("file_01.rs"))
    });
}

#[gpui::test]
fn a_replacement_file_cannot_inherit_a_pinned_stage_press(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support::repo_ops_rev;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_01.rs"));
    draw_and_drain_test_window(cx);
    let button = "diff_stream_pinned_stage_1";
    let point = cx.debug_bounds(button).expect("file_01's Stage").center();
    cx.simulate_mouse_down(point, gpui::MouseButton::Left, gpui::Modifiers::default());

    let mut staged = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    staged.repos[0].status = status_without(&staged, "file_01.rs");
    staged.repos[0].diff_state.diff_target = None;
    apply_state(cx, &view, Arc::new(staged));
    wait_until(cx, "the next file to replace the first", |cx| {
        sync_store_snapshot(cx, &view);
        selected_path(cx, &view).as_deref() == Some(Path::new("file_02.rs"))
    });
    assert_eq!(
        cx.debug_bounds(button).expect("file_02's Stage").center(),
        point
    );

    let before = repo_ops_rev(&view, cx, RepoId(7101));
    cx.simulate_mouse_up(point, gpui::MouseButton::Left, gpui::Modifiers::default());
    drain_store_worker(&view, cx);
    assert_eq!(repo_ops_rev(&view, cx, RepoId(7101)), before);
}

/// Split from the tracked changes, a path's section is read from the status.
/// A selected untracked file added outside the app is gone from it while
/// still the selection: the stream keeps walking the untracked section it
/// was in, where the other untracked files still are.
#[gpui::test]
fn a_selected_file_that_left_the_status_keeps_the_streams_section(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.set_change_tracking_view(ChangeTrackingView::SplitUntracked, cx)
        });
        let _ = window.draw(app);
    });
    let paths: Vec<String> = (0..6).map(|ix| format!("file_{ix:02}.rs")).collect();
    let mut untracked = (*stream_state(&paths, "file_00.rs")).clone();
    let Loadable::Ready(status) = &untracked.repos[0].status else {
        panic!("the stream's repository has a status");
    };
    let mut status = RepoStatus::clone(status);
    status.unstaged = Arc::new(
        status
            .unstaged
            .iter()
            .map(|file| FileStatus {
                kind: FileStatusKind::Untracked,
                ..file.clone()
            })
            .collect(),
    );
    untracked.repos[0].status = Loadable::Ready(status.into());
    apply_state(cx, &view, Arc::new(untracked));
    draw_and_drain_test_window(cx);
    let keys = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.section_keys()
        })
    };
    assert_eq!(keys(cx).len(), 6);

    // Added from a terminal: gone from the status, still the selection.
    let mut gone = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    gone.repos[0].status = status_without(&gone, "file_00.rs");
    apply_state(cx, &view, Arc::new(gone));
    draw_and_drain_test_window(cx);

    assert_eq!(
        keys(cx),
        paths[1..]
            .iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>(),
        "the other untracked files are still streamed"
    );
}

/// A submodule is a card, not a section session: the session would load a
/// patch and no summary. Its button hands it to the single-file view.
#[gpui::test]
fn a_submodule_is_a_card_that_opens_its_summary(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths = vec!["vendor/lib".to_string(), "z.rs".to_string()];
    let mut state = (*stream_state(&paths, "z.rs")).clone();
    state.repos[0].submodules = Loadable::Ready(vec![submodule("vendor/lib")].into());
    apply_state(cx, &view, Arc::new(state));
    drain_store_worker(&view, cx);

    let submodule = DiffTarget::working_tree("vendor/lib".into(), DiffArea::Unstaged);
    let loads_it = cx.update(|_, app| {
        view.read(app).store.snapshot().repos[0]
            .diff_sessions
            .values()
            .any(|session| session.target == submodule)
    });
    assert!(!loads_it, "the submodule opens no diff session");
    let icon = cx
        .debug_bounds("diff_stream_section_submodule_icon_0")
        .expect("submodule heading");
    assert!(
        cx.debug_bounds("diff_stream")
            .unwrap()
            .contains(&icon.center())
    );
    assert!(cx.debug_bounds("diff_stream_section_stage_0").is_none());
    assert!(cx.debug_bounds("diff_stream_section_stage_1").is_some());

    let show = cx
        .debug_bounds("diff_stream_card_action")
        .expect("the card offers the summary");
    cx.simulate_click(show.center(), gpui::Modifiers::default());
    wait_until(cx, "the single-file view takes the submodule", |cx| {
        let state = cx.update(|_, app| view.read(app).store.snapshot());
        let diff = &state.repos[0].diff_state;
        diff.diff_target.as_ref() == Some(&submodule) && diff.stream_scope.is_none()
    });
}

/// A stream with no selected file walks its own scope's list, never the
/// list the previously active repository's stream walked.
#[gpui::test]
fn a_stream_without_a_selection_never_borrows_another_repositorys_list(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let file = |path: &str| FileStatus {
        path: path.into(),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    };
    // The first repository streams its staged list.
    let mut first = opening_repo_state(RepoId(7101), Path::new("/tmp/gitcomet_stream_first"));
    first.open = Loadable::Ready(());
    first.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::new(vec![file("first_staged.rs")]),
            unstaged: Arc::default(),
        }
        .into(),
    );
    first.diff_state.diff_target = Some(DiffTarget::working_tree(
        "first_staged.rs".into(),
        DiffArea::Staged,
    ));
    first.diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Staged,
    });
    // The second streams its unstaged list and has no selected file.
    let mut second = opening_repo_state(RepoId(7102), Path::new("/tmp/gitcomet_stream_second"));
    second.open = Loadable::Ready(());
    second.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::new(vec![file("second_staged.rs")]),
            unstaged: Arc::new(vec![file("second_a.rs"), file("second_b.rs")]),
        }
        .into(),
    );
    second.diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Unstaged,
    });
    let mut state = (*app_state_with_active_repo(first)).clone();
    state.repos.push(second);
    state.diff_selection_mode = DiffSelectionMode::Stream;
    apply_state(cx, &view, Arc::new(state.clone()));
    draw_and_drain_test_window(cx);

    state.active_repo = Some(RepoId(7102));
    apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);

    let keys = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.section_keys()
    });
    assert_eq!(
        keys,
        [
            std::path::PathBuf::from("second_a.rs"),
            std::path::PathBuf::from("second_b.rs")
        ],
        "the second repository's own unstaged files"
    );
}

/// A commit's details reload under the stream (another commit is being
/// selected, or the tab was left): the list is unavailable, not empty, and
/// the stream keeps its files instead of showing "Commit · 0 files".
#[gpui::test]
fn a_commit_stream_keeps_its_files_while_its_list_is_unavailable(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..6).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, commit_stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let keys = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.section_keys()
        })
    };
    assert_eq!(keys(cx).len(), 6);
    assert!(cx.debug_bounds("diff_stream_section_stage_0").is_none());
    assert!(cx.debug_bounds("diff_stream_section_unstage_0").is_none());

    let mut loading = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    loading.repos[0].history_state.commit_details = Loadable::Loading;
    apply_state(cx, &view, Arc::new(loading));
    draw_and_drain_test_window(cx);

    assert_eq!(keys(cx).len(), 6, "the files stay while the list reloads");
}

/// Scrolling a commit's stream moves the selection, and the commit's file
/// list must follow it as the status list does.
#[gpui::test]
fn the_commit_file_list_follows_the_viewed_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let paths: Vec<String> = (0..60).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, commit_stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let (_, tops) = stream_scroll(cx, &view);
    // The row the commit's file list was last asked to show.
    let asked = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let details = view.read(app).details_pane.read(app);
            let scroll = details.commit_files_scroll.0.borrow();
            scroll
                .deferred_scroll_to_item
                .map(|deferred| deferred.item_index)
        })
    };
    assert_ne!(asked(cx), Some(40));

    scroll_stream_to(cx, &view, tops[40] + gpui::px(4.0));
    wait_until(cx, "the commit's file list to follow", |cx| {
        sync_store_snapshot(cx, &view);
        asked(cx) == Some(40)
    });
}
