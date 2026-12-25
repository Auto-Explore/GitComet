use super::ownership::commit_stream_state;
use super::{
    AppStore, ChangeTrackingView, DiffArea, DiffTarget, FileStatusKind, GitCometView, Loadable,
    RepoId, StreamScope, TestBackend, apply_state, draw_and_drain_test_window, scroll_stream_to,
    selected_path, stream_state,
};
use crate::view::PopoverKind;
use gitcomet_core::domain::{CommitFileChange, CommitId};
use gitcomet_state::model::{ComparisonSource, RangeSelection};
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{Entity, Modifiers, MouseButton, point, px};
use std::path::Path;
use std::sync::Arc;

fn heading_menu(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    button: &'static str,
) -> PopoverKind {
    let copy = cx
        .debug_bounds(button)
        .unwrap_or_else(|| panic!("missing {button} for {:?}", selected_path(cx, view)));
    let title = point(copy.left() - px(16.0), copy.center().y);
    let menu = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        })
    };
    let selected = selected_path(cx, view);
    cx.simulate_mouse_down(title, MouseButton::Right, Modifiers::default());
    assert_eq!(menu(cx), None);
    cx.simulate_mouse_up(title, MouseButton::Right, Modifiers::default());
    draw_and_drain_test_window(cx);
    let kind = menu(cx).expect("file menu after right click");
    assert_eq!(selected_path(cx, view), selected);
    assert!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_none()
    );
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });
    kind
}

#[gpui::test]
fn both_headings_use_the_clicked_status_files_menu(cx: &mut gpui::TestAppContext) {
    let paths = (0..8).map(|ix| format!("dir/{ix}.rs")).collect::<Vec<_>>();
    for (area, kind) in [
        (DiffArea::Unstaged, FileStatusKind::Modified),
        (DiffArea::Unstaged, FileStatusKind::Untracked),
        (DiffArea::Staged, FileStatusKind::Added),
    ] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_change_tracking_view(ChangeTrackingView::SplitUntracked, cx)
            })
        });
        let mut state = stream_state(&paths, &paths[0]);
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        let Loadable::Ready(status) = &mut repo.status else {
            unreachable!()
        };
        let status = Arc::make_mut(status);
        for file in Arc::make_mut(&mut status.unstaged) {
            file.kind = kind;
        }
        if area == DiffArea::Staged {
            std::mem::swap(&mut status.staged, &mut status.unstaged);
        }
        repo.diff_state.diff_target = Some(DiffTarget::working_tree(paths[0].clone().into(), area));
        repo.diff_state.stream_scope = Some(StreamScope::Worktree { area });
        apply_state(cx, &view, state);
        draw_and_drain_test_window(cx);
        let expected = |ix: usize| PopoverKind::StatusFileMenu {
            repo_id: RepoId(7101),
            area,
            path: paths[ix].clone().into(),
        };
        assert_eq!(
            heading_menu(cx, &view, "diff_stream_section_copy_1"),
            expected(1)
        );
        scroll_stream_to(cx, &view, px(75.0));
        assert_eq!(
            heading_menu(cx, &view, "diff_stream_pinned_copy_0"),
            expected(0)
        );
    }
}

#[gpui::test]
fn the_line_menu_shortcut_edits_its_own_streamed_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    let paths = ["first.rs".to_owned(), "second.rs".to_owned()];
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    super::markers::load_edits(cx, &view, &paths[1], 10, &[3]);
    cx.update(|window, app| {
        let renderer = super::renderers_of(&view, app)[1].clone();
        renderer.update(app, |pane, cx| {
            pane.open_diff_editor_context_menu(
                0,
                crate::view::DiffTextRegion::SplitRight,
                point(px(100.0), px(100.0)),
                window,
                cx,
            );
        });
    });
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            assert!(
                host.menu_edit_enabled(cx),
                "{:?}",
                host.open_menu_labels_for_test(cx)
            );
        })
    });
    super::press_key(cx, "alt-e");
    super::wait_for_stream(cx, &view, "the menu edits the second file", |_| {
        let state = store.snapshot();
        let diff = &state.repos[0].diff_state;
        diff.edit_mode
            && diff.diff_target.as_ref().and_then(DiffTarget::file_path)
                == Some(Path::new("second.rs"))
    });
    cx.update(|window, app| window.run_next_frame_callbacks(app));
    draw_and_drain_test_window(cx);
    let primary = crate::view::test_support::diff_renderer(cx, &view);
    assert!(cx.update(|window, app| {
        primary
            .read(app)
            .file_editor_input
            .read(app)
            .focus_handle()
            .is_focused(window)
    }));
}

#[gpui::test]
fn exiting_the_editor_keeps_the_file_opened_from_its_heading(cx: &mut gpui::TestAppContext) {
    use super::sections::choose_heading_action;
    let dir = tempfile::tempdir().unwrap();
    let paths = ["first.txt".to_owned(), "second.txt".to_owned()];
    let (view, cx) =
        super::markers::changed_files(cx, dir.path(), &paths, "base\n", |_| "edited\n".into());
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let loaded = |cx: &mut VisualTestContext| {
        super::wait_for_stream(cx, &view, "both files rendered", |cx| {
            cx.update(|_, app| {
                let stream = stream.read(app);
                paths.iter().all(|path| {
                    stream.file_is_loaded(
                        &DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
                        app,
                    )
                })
            })
        });
        draw_and_drain_test_window(cx);
        super::drain_store_worker(&view, cx);
    };
    let [first, second] = paths.each_ref().map(Path::new);
    loaded(cx);
    assert_eq!(selected_path(cx, &view).as_deref(), Some(first));
    choose_heading_action(cx, "diff_stream_section_path_1");
    choose_heading_action(cx, "context_menu_edit_file");
    super::wait_for_stream(cx, &view, "editing second.txt", |cx| {
        cx.debug_bounds("diff_title_text").is_some()
            && cx.update(|_, app| view.read(app).state.repos[0].diff_state.edit_mode)
    });
    assert_eq!(selected_path(cx, &view).as_deref(), Some(second));
    choose_heading_action(cx, "diff_title_text");
    choose_heading_action(cx, "context_menu_exit_editing");
    loaded(cx);
    assert_eq!(
        cx.update(|_, app| stream.read(app).file_position()),
        Some((1, 2))
    );
    assert_eq!(selected_path(cx, &view).as_deref(), Some(second));
}

#[gpui::test]
fn the_heading_menu_discards_only_its_file_even_inside_a_multi_selection(
    cx: &mut gpui::TestAppContext,
) {
    use super::sections::choose_heading_action;
    use crate::view::{StatusMultiSelection, StatusSection};
    let dir = tempfile::tempdir().unwrap();
    let paths = ["first.txt".to_owned(), "second.txt".to_owned()];
    let (view, cx) =
        super::markers::changed_files(cx, dir.path(), &paths, "base\n", |_| "edited\n".into());
    super::wait_for_stream(cx, &view, "two files loaded", |cx| {
        cx.update(|_, app| {
            let repo = &view.read(app).state.repos[0];
            repo.diff_sessions.len() == 2
                && repo
                    .diff_sessions
                    .values()
                    .all(|session| !session.is_loading())
        })
    });
    cx.update(|_, app| {
        let root = view.read(app);
        let id = root.state.repos[0].id;
        root.details_pane.clone().update(app, |pane, _| {
            pane.status_multi_selection.insert(
                id,
                StatusMultiSelection {
                    explicit_section: Some(StatusSection::CombinedUnstaged),
                    unstaged: paths.iter().map(Into::into).collect(),
                    ..Default::default()
                },
            );
            assert_eq!(
                pane.status_selected_paths_for_area(id, DiffArea::Unstaged)
                    .len(),
                2
            );
        });
    });
    choose_heading_action(cx, "diff_stream_section_path_1");
    assert!(cx.debug_bounds("context_menu_stage").is_some());
    choose_heading_action(cx, "context_menu_discard_changes");
    choose_heading_action(cx, "discard_changes_go");
    // Git replaces the file by removing it first, so a read can miss it.
    super::wait_until(cx, "second file discarded", |_| {
        std::fs::read_to_string(dir.path().join(&paths[1])).is_ok_and(|text| text == "base\n")
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&paths[0])).unwrap(),
        "edited\n"
    );
}

#[gpui::test]
fn heading_menus_retain_rename_and_comparison_submodule_details(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let paths = ["a.rs".into(), "dir/new.rs".into()];
    let mut state = commit_stream_state(&paths, &paths[0]);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(details) = &mut repo.history_state.commit_details else {
        unreachable!()
    };
    let details = Arc::make_mut(details);
    let file = &mut details.files[1];
    file.kind = FileStatusKind::Renamed;
    file.old_path = Some("old.rs".into());
    let renamed = DiffTarget::commit_change(details.id.clone(), file);
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    let PopoverKind::ChangeFileMenu {
        repo_id: RepoId(7101),
        target,
        kind: FileStatusKind::Renamed,
        is_submodule: false,
    } = heading_menu(cx, &view, "diff_stream_section_copy_1")
    else {
        panic!("renamed file menu");
    };
    assert_eq!(target, renamed);
    assert_eq!(target.old_file_path(), Some(Path::new("old.rs")));

    let mut state = stream_state(&paths, &paths[0]);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let from = CommitId("base".into());
    let to = Some(CommitId("tip".into()));
    repo.history_state.range_selection = Some(RangeSelection {
        from: from.clone(),
        to: to.clone(),
        from_label: "base".into(),
        to_label: "tip".into(),
        base: None,
        options: Default::default(),
        source: ComparisonSource::Explicit,
    });
    let mut submodule = CommitFileChange::new("dir/sub".into(), FileStatusKind::Modified);
    submodule.is_submodule = true;
    repo.history_state.range_files = Loadable::Ready(Arc::new(vec![
        CommitFileChange::new(paths[0].clone().into(), FileStatusKind::Modified),
        submodule,
    ]));
    repo.diff_state.diff_target = Some(DiffTarget::commit_range(
        from.clone(),
        to.clone(),
        Some(paths[0].clone().into()),
    ));
    repo.diff_state.stream_scope = Some(StreamScope::Range {
        from: from.clone(),
        to: to.clone(),
    });
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    assert_eq!(
        heading_menu(cx, &view, "diff_stream_section_copy_1"),
        PopoverKind::ChangeFileMenu {
            repo_id: RepoId(7101),
            target: DiffTarget::commit_range(from, to, Some("dir/sub".into())),
            kind: FileStatusKind::Modified,
            is_submodule: true,
        }
    );
}
