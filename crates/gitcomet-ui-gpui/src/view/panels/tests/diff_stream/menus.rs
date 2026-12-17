use super::ownership::commit_stream_state;
use super::{
    AppStore, ChangeTrackingView, DiffArea, DiffTarget, FileStatusKind, GitCometView, Loadable,
    RepoId, StreamScope, TestBackend, apply_state, draw_and_drain_test_window, scroll_stream_to,
    selected_path, stream_state,
};
use crate::view::PopoverKind;
use gitcomet_core::domain::{CommitFileChange, CommitId};
use gitcomet_state::model::{ComparisonSource, RangeSelection};
use gpui::{Entity, Modifiers, MouseButton, VisualTestContext, point, px};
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
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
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
fn heading_menus_retain_rename_and_comparison_submodule_details(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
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
