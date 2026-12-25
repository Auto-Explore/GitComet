//! History through the real store and asynchronous file renderers.

use super::{GitCometView, choose_row, cursor, dispatch, menu_rows, settle, step};
use crate::view::test_support::{diff_renderer, redraw};
use crate::view::tests::hosted_panes::{open_repository_of, settle as draw_until};
use crate::view::{DiffContentMode, DiffScrollSync, DiffViewMode};
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_state::model::{Loadable, RepoId};
use gitcomet_state::msg::Msg;
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{Entity, Pixels, TestAppContext, point, px};
use std::sync::Arc;

mod blame;

const REPO: RepoId = RepoId(1);

fn open(
    cx: &mut TestAppContext,
    stream: bool,
) -> (
    tempfile::TempDir,
    Entity<GitCometView>,
    &mut VisualTestContext,
) {
    let (dir, store, view, cx) =
        open_repository_of(cx, Arc::new(gitcomet_git_gix::GixBackend), 480, [28, 54]);
    let long_line = "wide ".repeat(120);
    let base = (0..480)
        .map(|row| match row {
            204 => format!("a {row} {long_line}\n"),
            _ => format!("a {row}\n"),
        })
        .collect::<String>();
    std::fs::write(dir.path().join("a.rs"), base).unwrap();
    crate::test_support::git(dir.path(), &["add", "a.rs"]);
    // Distinct hunks with enough context between them for collapsed mode.
    let text = (0..480)
        .map(|row| match row {
            204 => format!("a {row} {long_line}\n"),
            n if n % 20 == 0 => format!("edited a {row}\n"),
            _ => format!("a {row}\n"),
        })
        .collect::<String>();
    std::fs::write(dir.path().join("a.rs"), text).unwrap();
    show_changes(cx, &view, &store, stream);
    (dir, view, cx)
}

fn show_changes(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    store: &gitcomet_state::store::AppStore,
    stream: bool,
) {
    let mut state = (*store.snapshot()).clone();
    let repo = &mut state.repos[0];
    let git = store.repository(repo.id, repo.lifetime()).unwrap();
    repo.status = Loadable::Ready(Arc::new(git.status(&Default::default()).unwrap()));
    store.replace_snapshot_for_test(Arc::new(state));
    settle(view, cx);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_word_wrap(false, cx);
            root.set_diff_scroll_sync(DiffScrollSync::None, cx);
            root.set_diff_stream(stream, cx);
        })
    });
    select(cx, view, "a.rs");
}

fn select(cx: &mut VisualTestContext, view: &Entity<GitCometView>, path: &str) {
    dispatch(
        view,
        cx,
        Msg::SelectDiff {
            repo_id: REPO,
            target: DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
        },
    );
}

fn wait_for_file(cx: &mut VisualTestContext, view: &Entity<GitCometView>, path: &str) {
    let store = cx.update(|_, app| view.read(app).store.clone());
    let renderer = diff_renderer(cx, view);
    draw_until(cx, view, &store, path, |cx| {
        cx.update(|_, app| {
            let pane = renderer.read(app);
            pane.stream_body().is_none()
                && pane.rendered_diff_target().and_then(DiffTarget::file_path)
                    == Some(std::path::Path::new(path))
                && !pane.review_diff_is_loading()
                && pane.diff_list_built.rows >= 480
                && pane.diff_scroll.0.borrow().base_handle.max_offset().y > px(5000.)
        })
    });
}

fn split_scrolls(pane: &crate::view::panes::diff::DiffRenderer) -> [gpui::ScrollHandle; 2] {
    [&pane.diff_scroll, &pane.diff_split_right_scroll]
        .map(|column| column.0.borrow().base_handle.clone())
}

fn offsets(cx: &mut VisualTestContext, view: &Entity<GitCometView>) -> [Pixels; 2] {
    let renderer = diff_renderer(cx, view);
    cx.update(|_, app| split_scrolls(renderer.read(app)).map(|column| column.offset().y))
}

fn scroll(cx: &mut VisualTestContext, view: &Entity<GitCometView>, y: [Pixels; 2]) {
    let renderer = diff_renderer(cx, view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            for (column, offset) in split_scrolls(pane).iter().zip(y) {
                column.set_offset(point(px(0.), offset));
            }
            cx.notify();
        });
    });
    redraw(cx);
    assert_eq!(offsets(cx, view), y);
}

#[gpui::test]
fn back_forward_and_menu_jumps_restore_both_columns_per_visit(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let a = cursor(&view, cx);
    let first = [px(-1903.), px(-3045.)];
    scroll(cx, &view, first);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    let second = [px(-4077.), px(-5261.)];
    scroll(cx, &view, second);
    step(&view, cx, false);
    wait_for_file(cx, &view, "a.rs");
    assert_eq!(offsets(cx, &view), first);
    let moved = [px(-2637.), px(-1816.)];
    scroll(cx, &view, moved);
    step(&view, cx, true);
    wait_for_file(cx, &view, "b.rs");
    assert_eq!(offsets(cx, &view), second);
    select(cx, &view, "a.rs");
    wait_for_file(cx, &view, "a.rs");
    assert_ne!(offsets(cx, &view), moved, "a fresh visit starts normally");
    let row = menu_rows(&view, cx, false)
        .into_iter()
        .find(|row| row.entry == a)
        .unwrap();
    choose_row(&view, cx, false, row);
    wait_for_file(cx, &view, "a.rs");
    assert_eq!(offsets(cx, &view), moved);
}

fn stream_position(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
) -> Option<(Pixels, Pixels)> {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let tops = stream.section_tops();
        (tops.len() == 3 && tops[1] > px(5000.) && tops[2] - tops[1] > px(5000.))
            .then(|| (stream.scroll_top(), tops[1]))
    })
}

fn wait_for_stream(cx: &mut VisualTestContext, view: &Entity<GitCometView>) -> (Pixels, Pixels) {
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, view, &store, "both loaded files", |cx| {
        stream_position(cx, view).is_some()
    });
    stream_position(cx, view).unwrap()
}

fn scroll_to_second(cx: &mut VisualTestContext, view: &Entity<GitCometView>, into: Pixels) {
    let (_, second) = wait_for_stream(cx, view);
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.clone();
        stream.update(app, |stream, cx| stream.scroll_to(second + into, cx));
    });
    redraw(cx);
    settle(view, cx);
    wait_for_place(cx, view, into);
}

/// Waits until the window shows the second file from `into` below its heading.
/// Back shows the heading first, and the place in the file once its rows are
/// measured.
fn wait_for_place(cx: &mut VisualTestContext, view: &Entity<GitCometView>, into: Pixels) {
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, view, &store, "the place in the second file", |cx| {
        stream_position(cx, view).is_some_and(|(top, second)| top - second == into)
    });
}

#[gpui::test]
fn returning_from_edit_finds_the_same_line_in_the_loaded_stream(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, true);
    let into = px(3651.);
    scroll_to_second(cx, &view, into);
    dispatch(
        &view,
        cx,
        Msg::OpenFileEditor {
            repo_id: REPO,
            path: "b.rs".into(),
        },
    );
    assert!(cx.update(|_, app| view.read(app).active_repo().unwrap().diff_state.edit_mode));
    step(&view, cx, false);
    wait_for_place(cx, &view, into);
}

#[gpui::test]
fn returning_to_a_stream_visit_with_infinity_off_shows_the_visible_file(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, true);
    let into = px(2503.);
    scroll_to_second(cx, &view, into);
    dispatch(
        &view,
        cx,
        Msg::OpenFileEditor {
            repo_id: REPO,
            path: "b.rs".into(),
        },
    );
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_stream(false, cx)));
    settle(&view, cx);
    step(&view, cx, false);
    wait_for_file(cx, &view, "b.rs");
    assert_eq!(offsets(cx, &view), [-into, -into]);
}

fn row_pitch(cx: &mut VisualTestContext, view: &Entity<GitCometView>) -> Pixels {
    let pane = diff_renderer(cx, view);
    cx.update(|_, app| pane.read(app).diff_list_built.pitch().unwrap())
}

#[gpui::test]
fn latest_inline_and_collapsed_choices_find_the_nearest_visible_line(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let pitch = row_pitch(cx, &view);
    // Source line 170 is hidden between the hunks around 161 and 181.
    let y = -(pitch * 169. + px(6.));
    scroll(cx, &view, [y, y]);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx);
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        })
    });
    step(&view, cx, false);
    let pane = diff_renderer(cx, &view);
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, &view, &store, "collapsed a.rs", |cx| {
        cx.update(|_, app| {
            let pane = pane.read(app);
            pane.is_collapsed_diff_projection_active()
                && !pane.review_diff_is_loading()
                && pane.diff_list_built.rows > 100
        })
    });
    let y = -offsets(cx, &view)[0];
    let row = (y / pitch).floor() as usize;
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert_eq!(pane.diff_view, DiffViewMode::Inline);
        assert_eq!(pane.hosted_line_numbers(row).1, Some(164));
    });
    assert_eq!(y - pitch * row as f32, px(6.));
}

#[gpui::test]
fn back_with_stream_enabled_resolves_the_source_line_in_the_new_layout(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let pitch = row_pitch(cx, &view);
    let y = -(pitch * 245. + px(7.));
    scroll(cx, &view, [y, y]);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx);
            root.set_diff_stream(true, cx);
        })
    });
    settle(&view, cx);
    step(&view, cx, false);
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, &view, &store, "the place in the first file", |cx| {
        stream_position(cx, &view).is_some_and(|(top, _)| top > px(0.))
    });
    let (top, _) = wait_for_stream(cx, &view);
    let row = (top / pitch).floor() as usize;
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let target = DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged);
        let pane = stream.file_renderer(&target).unwrap().read(app);
        assert_eq!(pane.diff_view, DiffViewMode::Inline);
        assert_ne!(row, 245);
        assert_eq!(pane.hosted_line_numbers(row).1, Some(246));
    });
    assert_eq!(top - pitch * row as f32, px(7.));
}

#[gpui::test]
fn back_keeps_the_wrapped_segment_and_partial_row(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    settle(&view, cx);
    let pane = diff_renderer(cx, &view);
    let pitch = row_pitch(cx, &view);
    let visual = cx.update(|_, app| {
        let pane = pane.read(app);
        let visual = pane.diff_visual_ix_for_source_visible_ix(204) + 2;
        assert_eq!(
            pane.diff_source_visible_ix_for_visible_ix(visual),
            Some(204)
        );
        visual
    });
    let y = -(pitch * visual as f32 + px(9.));
    scroll(cx, &view, [y, y]);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    step(&view, cx, false);
    wait_for_file(cx, &view, "a.rs");
    assert_eq!(offsets(cx, &view), [y, y]);
}

#[gpui::test]
fn editing_and_the_diff_keep_separate_history_positions(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let y = [px(-3194.), px(-2413.)];
    scroll(cx, &view, y);
    dispatch(
        &view,
        cx,
        Msg::OpenFileEditor {
            repo_id: REPO,
            path: "a.rs".into(),
        },
    );
    let pane = diff_renderer(cx, &view);
    let store = cx.update(|_, app| view.read(app).store.clone());
    let editor =
        |cx: &mut VisualTestContext| cx.update(|_, app| pane.read(app).file_editor_scroll.clone());
    draw_until(cx, &view, &store, "editor loaded", |cx| {
        editor(cx).max_offset().y > px(5500.)
    });
    editor(cx).set_offset(point(px(0.), px(-4875.)));
    redraw(cx);
    assert_eq!(editor(cx).offset().y, px(-4875.));
    step(&view, cx, false);
    wait_for_file(cx, &view, "a.rs");
    assert_eq!(offsets(cx, &view), y);
    step(&view, cx, true);
    draw_until(cx, &view, &store, "editor scrolled", |cx| {
        editor(cx).offset().y == px(-4875.)
    });
}

#[gpui::test]
fn exit_editing_resumes_the_stream_without_a_history_command(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, true);
    let into = px(3651.);
    scroll_to_second(cx, &view, into);
    dispatch(
        &view,
        cx,
        Msg::OpenFileEditor {
            repo_id: REPO,
            path: "b.rs".into(),
        },
    );
    dispatch(&view, cx, Msg::ExitDiffEditMode { repo_id: REPO });
    wait_for_place(cx, &view, into);
}

#[gpui::test]
fn split_columns_keep_their_own_horizontal_offsets(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let pane = diff_renderer(cx, &view);
    let y = -(row_pitch(cx, &view) * 201. + px(3.));
    scroll(cx, &view, [y, y]);
    let columns = cx.update(|_, app| split_scrolls(pane.read(app)));
    let x = [px(-113.), px(-223.)];
    for (column, x) in columns.iter().zip(x) {
        assert!(column.max_offset().x > -x);
        column.set_offset(point(x, y));
    }
    redraw(cx);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    step(&view, cx, false);
    wait_for_file(cx, &view, "a.rs");
    redraw(cx);
    for (column, x) in columns.iter().zip(x) {
        assert_eq!(column.offset(), point(x, y));
    }
}

#[gpui::test]
fn back_restores_a_rendered_markdown_diff(cx: &mut TestAppContext) {
    let (dir, view, cx) = open(cx, false);
    let path = dir.path().join("notes.md");
    let body = (0..200)
        .map(|n| format!("Paragraph {n}.\n\n"))
        .collect::<String>();
    std::fs::write(&path, format!("Before\n\n{body}")).unwrap();
    crate::test_support::git(dir.path(), &["add", "notes.md"]);
    std::fs::write(&path, format!("After\n\n{body}")).unwrap();
    select(cx, &view, "notes.md");
    let renderer = diff_renderer(cx, &view);
    let store = cx.update(|_, app| view.read(app).store.clone());
    let document = cx.update(|_, app| {
        renderer
            .read(app)
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .clone()
    });
    let wait = |cx: &mut VisualTestContext| {
        draw_until(cx, &view, &store, "rendered Markdown", |cx| {
            cx.debug_bounds("diff_markdown_preview_container").is_some()
                && document.max_offset().y > px(4000.)
        })
    };
    wait(cx);
    document.set_offset(point(px(0.), px(-2179.)));
    redraw(cx);
    assert_eq!(document.offset().y, px(-2179.));
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    step(&view, cx, false);
    wait(cx);
    assert_eq!(document.offset().y, px(-2179.));
}

#[gpui::test]
fn preview_search_reveals_its_match_after_back(cx: &mut TestAppContext) {
    let (dir, view, cx) = open(cx, false);
    let store = cx.update(|_, app| view.read(app).store.clone());
    let path = "preview.txt";
    std::fs::write(
        dir.path().join(path),
        format!("{}needle\n", "row\n".repeat(480)),
    )
    .unwrap();
    show_changes(cx, &view, &store, false);
    select(cx, &view, path);
    let renderer = diff_renderer(cx, &view);
    let scroll = cx.update(|_, app| {
        renderer
            .read(app)
            .worktree_preview_scroll
            .0
            .borrow()
            .base_handle
            .clone()
    });
    let wait = |cx: &mut VisualTestContext, y: Pixels| {
        draw_until(cx, &view, &store, "long file preview", |cx| {
            cx.update(|_, app| {
                let pane = renderer.read(app);
                pane.is_file_preview_active() && matches!(pane.worktree_preview, Loadable::Ready(_))
            }) && scroll.max_offset().y > px(5000.)
                && scroll.offset().y == y
        });
    };
    wait(cx, px(0.));
    scroll.set_offset(point(px(0.), px(-1247.)));
    redraw(cx);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    step(&view, cx, false);
    wait(cx, px(-1247.));
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.diff_search_active = true;
            pane.diff_search_input
                .update(cx, |input, cx| input.set_text("needle", cx));
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.diff_search_recompute_matches_and_scroll_to_first();
            cx.notify();
        });
    });
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| renderer.read(app).diff_search_current_match_row()),
        Some(480)
    );
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
}

#[gpui::test]
fn editor_history_waits_for_the_destination_buffer(cx: &mut TestAppContext) {
    let (_dir, view, cx) = open(cx, false);
    let pane = diff_renderer(cx, &view);
    let store = cx.update(|_, app| view.read(app).store.clone());
    let editor = cx.update(|_, app| pane.read(app).file_editor_scroll.clone());
    let wait = |cx: &mut VisualTestContext, file: &str| {
        draw_until(cx, &view, &store, file, |cx| {
            cx.update(|_, app| {
                let pane = pane.read(app);
                pane.file_editor_path().as_deref() == Some(std::path::Path::new(file))
                    && !pane.file_editor_loading()
                    && editor.max_offset().y > px(5500.)
            })
        })
    };
    for (file, y) in [("a.rs", px(-1277.)), ("b.rs", px(-4038.))] {
        dispatch(
            &view,
            cx,
            Msg::OpenFileEditor {
                repo_id: REPO,
                path: file.into(),
            },
        );
        wait(cx, file);
        editor.set_offset(point(px(0.), y));
        redraw(cx);
        assert_eq!(editor.offset().y, y);
    }
    step(&view, cx, false);
    wait(cx, "a.rs");
    assert_eq!(editor.offset().y, px(-1277.));
    step(&view, cx, true);
    wait(cx, "b.rs");
    assert_eq!(editor.offset().y, px(-4038.));
}

#[gpui::test]
fn forward_keeps_a_stream_position_when_the_latest_viewed_report_is_unpublished(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = open(cx, true);
    let (_, second) = wait_for_stream(cx, &view);
    let into = px(3607.);
    let store = cx.update(|_, app| {
        let root = view.read(app);
        let stream = root.main_pane.read(app).diff_stream.clone();
        let store = root.store.clone();
        stream.update(app, |stream, cx| stream.scroll_to(second + into, cx));
        store
    });
    redraw(cx);
    super::reduced(&store);
    let selected = |state: &gitcomet_state::model::AppState| {
        state.repos[0]
            .diff_state
            .diff_target
            .as_ref()
            .and_then(DiffTarget::file_path)
            .map(std::path::PathBuf::from)
    };
    assert_eq!(selected(&store.snapshot()), Some("b.rs".into()));
    assert_eq!(
        cx.update(|_, app| selected(&view.read(app).state)),
        Some("a.rs".into())
    );
    // Back acts on the newest store state while the window still shows the old visit.
    step(&view, cx, false);
    assert_eq!(selected(&store.snapshot()), None);
    step(&view, cx, true);
    wait_for_place(cx, &view, into);
}

#[gpui::test]
fn the_active_short_file_at_the_end_survives_history_navigation(cx: &mut TestAppContext) {
    let (dir, view, cx) = open(cx, false);
    wait_for_file(cx, &view, "a.rs");
    let file = dir.path().join("b.rs");
    let wide = "wide ".repeat(120);
    std::fs::write(&file, format!("before {wide}\n")).unwrap();
    crate::test_support::git(dir.path(), &["add", "b.rs"]);
    std::fs::write(&file, format!("after {wide}\n")).unwrap();
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_stream(true, cx)));
    settle(&view, cx);
    select(cx, &view, "b.rs");
    let store = cx.update(|_, app| view.read(app).store.clone());
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let measured = |cx: &mut VisualTestContext| {
        draw_until(cx, &view, &store, "short final file", |cx| {
            cx.update(|_, app| {
                let stream = stream.read(app);
                let tops = stream.section_tops();
                tops.len() == 3
                    && tops[1] > px(5000.)
                    && tops[2] - tops[1] < px(200.)
                    && stream.file_is_loaded(
                        &DiffTarget::working_tree("b.rs".into(), DiffArea::Unstaged),
                        app,
                    )
            })
        })
    };
    let position = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let stream = stream.read(app);
            (
                stream.file_position(),
                stream.scroll_top() - stream.section_tops()[1],
            )
        })
    };
    let target = DiffTarget::working_tree("b.rs".into(), DiffArea::Unstaged);
    let columns = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let pane = stream.read(app).file_renderer(&target).unwrap().read(app);
            split_scrolls(pane)
        })
    };
    measured(cx);
    // The rows are as wide as they were drawn the last time.
    redraw(cx);
    let x = [px(-113.), px(-223.)];
    for (column, x) in columns(cx).iter().zip(x) {
        assert!(column.max_offset().x > -x);
        column.set_offset(point(x, px(0.)));
    }
    redraw(cx);
    assert_eq!(columns(cx).map(|handle| handle.offset().x), x);
    let at_end = position(cx);
    assert_eq!(at_end.0, Some((1, 2)));
    assert!(at_end.1 < px(0.));
    step(&view, cx, false);
    step(&view, cx, true);
    measured(cx);
    assert_eq!(position(cx), at_end);
    assert_eq!(columns(cx).map(|handle| handle.offset().x), x);
    step(&view, cx, false);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_stream(false, cx)));
    settle(&view, cx);
    step(&view, cx, true);
    assert_eq!(
        store.snapshot().repos[0].diff_state.diff_target.as_ref(),
        Some(&target)
    );
}
