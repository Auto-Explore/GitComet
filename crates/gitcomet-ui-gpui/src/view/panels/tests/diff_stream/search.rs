//! The pane's search over the stream's files.

use super::ownership::commit_stream_state;
use super::*;
use crate::view::panes::diff::diff_search::DiffSearchOptions;
use gitcomet_core::domain::FileDiffText;
use gitcomet_ui_kit::test_support::VisualTestContext;

/// Opens the pane's search over the stream with `query`.
pub(super) fn search_stream(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    query: &'static str,
    options: DiffSearchOptions,
) {
    let opened = cx.update(|window, app| {
        let main_pane = view.read(app).main_pane.clone();
        main_pane.update(app, |pane, cx| pane.open_search_for_active_view(window, cx))
    });
    assert!(opened, "the stream can be searched");
    cx.update(|_, app| {
        let renderer = view.read(app).diff_renderer.clone();
        renderer.update(app, |pane, cx| {
            pane.diff_search_options = options;
            pane.diff_search_query = query.into();
            cx.notify();
        });
    });
}

/// How many files the search has a count for, whether it has read them all,
/// and how many reads that took in all.
fn search_reads(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
) -> (Option<(usize, bool)>, usize) {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        (stream.search_progress(), stream.search_files_read())
    })
}

pub(super) fn wait_for_search(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    files: usize,
) -> usize {
    let most_live = std::cell::Cell::new(0);
    let mut counted = 0;
    loop {
        let progress = format!("the search to advance past {counted} of {files} files");
        wait_until(cx, &progress, |cx| {
            sync_store_snapshot(cx, view);
            cx.update(|_, app| {
                let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
                most_live.set(most_live.get().max(stream.loaded_sections().len()));
                stream
                    .search_progress()
                    .is_some_and(|(n, done)| n > counted || done)
            })
        });
        let (n, done) = search_reads(cx, view).0.expect("the search is active");
        if done {
            assert_eq!(n, files);
            return most_live.get();
        }
        assert!(n > counted && n <= files);
        counted = n;
    }
}

#[gpui::test]
fn search_batches_text_files_and_skips_unopened_pictures(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let mut paths: Vec<String> = (0..48).map(|ix| format!("file_{ix:02}.rs")).collect();
    let text_files = paths.len();
    paths.extend(["one.png".to_string(), "two.svg".into(), "three.mmd".into()]);
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    let peak = wait_for_search(cx, &view, text_files);
    draw_and_drain_test_window(cx);
    let retained = cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .loaded_sections()
            .len()
    });
    assert!(
        peak > retained + 1 && peak <= retained + 8,
        "{peak} loaded during search, {retained} retained"
    );
    assert_eq!(stream_scroll(cx, &view).0, px(0.0));
}

#[gpui::test]
fn search_reads_large_deferred_files_one_at_a_time(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..12).map(|ix| format!("long_{ix:02}.rs")).collect();
    apply_state(
        cx,
        &view,
        super::previews::counted_stream(&paths, FileStatusKind::Modified, 5_001),
    );
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    assert_eq!(wait_for_search(cx, &view, paths.len()), 1);
}

/// Counts were kept by path alone. Another commit holding the same paths
/// inherited the previous commit's counts and was never read.
#[gpui::test]
fn another_stream_over_the_same_paths_is_searched_again(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..12).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    assert_eq!(search_reads(cx, &view).1, paths.len());

    // A commit with the same paths: other content under the same names.
    apply_state(cx, &view, commit_stream_state(&paths, "file_00.rs"));
    wait_for_search(cx, &view, paths.len());

    assert_eq!(
        search_reads(cx, &view).1,
        paths.len() * 2,
        "every file of the new stream is read for itself"
    );
}

/// A file the working tree changed while it was off screen is read again;
/// the files that did not change keep their counts.
#[gpui::test]
fn a_file_changed_off_screen_is_searched_again(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..16).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    let read = search_reads(cx, &view).1;

    // The watcher reports an edit to a file far below the viewport.
    let mut edited = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    edited.repos[0].worktree_change_rev += 1;
    edited.repos[0].worktree_changed_paths =
        gitcomet_state::msg::ChangedPaths::known(vec!["file_12.rs".into()]);
    apply_state(cx, &view, Arc::new(edited));
    wait_for_search(cx, &view, paths.len());

    assert_eq!(
        search_reads(cx, &view).1,
        read + 1,
        "only the edited file is read again"
    );
}

/// An index change names no path and can rewrite a diff whose status entry
/// and line counts stay the same (a hunk staged from a terminal): every
/// file is read again.
#[gpui::test]
fn an_index_change_searches_every_file_again(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..12).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    let read = search_reads(cx, &view).1;

    let mut indexed = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    indexed.repos[0].diff_base_rev += 1;
    apply_state(cx, &view, Arc::new(indexed));

    wait_for_search(cx, &view, paths.len());
    assert_eq!(search_reads(cx, &view).1, read + paths.len());
}

/// A file whose status changed kind (modified, now deleted) has other
/// content: it is read again, and only it.
#[gpui::test]
fn a_file_whose_listing_changed_is_searched_again(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..16).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    let read = search_reads(cx, &view).1;

    let mut relisted = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    let Loadable::Ready(status) = &relisted.repos[0].status else {
        panic!("the stream's repository has a status");
    };
    let mut status = RepoStatus::clone(status);
    let mut unstaged = Vec::clone(&status.unstaged);
    unstaged[12].kind = FileStatusKind::Deleted;
    status.unstaged = Arc::new(unstaged);
    relisted.repos[0].status = Loadable::Ready(status.into());
    apply_state(cx, &view, Arc::new(relisted));
    wait_for_search(cx, &view, paths.len());

    assert_eq!(
        search_reads(cx, &view).1,
        read + 1,
        "only the relisted file is read again"
    );
}

/// Rows are what a search counts, and the layout decides the rows: a count
/// taken inline says nothing about the split view.
#[gpui::test]
fn reselecting_a_matching_stream_default_keeps_the_current_search_match(
    cx: &mut gpui::TestAppContext,
) {
    use super::sections::choose_heading_action;
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) =
        super::markers::changed_files(cx, dir.path(), &["a.txt".into()], "old\n", |_| {
            "needle one\nneedle two\nneedle three\n".into()
        });
    choose_heading_action(cx, "diff_full");
    choose_heading_action(cx, "diff_split");
    choose_heading_action(cx, "diff_stream_section_split_0");
    choose_heading_action(cx, "diff_stream_section_full_0");
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, 1);
    let file = cx.update(|_, app| renderers_of(&view, app)[0].clone());
    cx.update(|_, app| file.update(app, |pane, _| pane.stream_search_select(1)));
    let selected = cx.update(|_, app| file.read(app).diff_search_current_match_row().unwrap());
    let reads = search_reads(cx, &view);
    for id in ["diff_full", "diff_split"] {
        choose_heading_action(cx, id);
        assert_eq!(search_reads(cx, &view), reads);
        cx.update(|_, app| {
            assert_eq!(
                file.read(app).diff_search_current_match_row(),
                Some(selected)
            )
        });
    }
}

#[gpui::test]
fn another_layout_is_searched_again(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..12).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    let read = search_reads(cx, &view).1;
    let layout = cx.update(|_, app| view.read(app).diff_renderer.read(app).diff_view);
    let other = match layout {
        DiffViewMode::Inline => DiffViewMode::Split,
        DiffViewMode::Split => DiffViewMode::Inline,
    };

    cx.update(|_, app| view.update(app, |this, cx| this.set_diff_view_mode(other, cx)));
    wait_for_search(cx, &view, paths.len());
    assert_eq!(search_reads(cx, &view).1, read + paths.len());
}

#[gpui::test]
fn a_temporary_engine_reaches_existing_and_new_files_and_recounts(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::diff_engine::DiffEngine;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..32).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    draw_and_drain_test_window(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());
    let renderer = diff_renderer(cx, &view);
    let default = cx.update(|_, app| renderer.read(app).effective_diff_engine());
    let other = match default {
        DiffEngine::Difftastic => DiffEngine::LineByLine,
        DiffEngine::LineByLine => DiffEngine::Difftastic,
    };
    let check = |cx: &mut VisualTestContext, engine| {
        cx.update(|_, app| {
            let sections = renderers_of(&view, app);
            assert!(!sections.is_empty());
            for section in sections {
                assert_eq!(section.read(app).effective_diff_engine(), engine);
            }
        });
    };
    for engine in [Some(other), None] {
        let read = search_reads(cx, &view).1;
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| pane.set_diff_engine_override(engine, cx));
        });
        draw_and_drain_test_window(cx);
        check(cx, engine.unwrap_or(default));
        wait_for_search(cx, &view, paths.len());
        assert_eq!(search_reads(cx, &view).1, read + paths.len());
        let (_, tops) = stream_scroll(cx, &view);
        scroll_stream_to(cx, &view, if engine.is_some() { tops[25] } else { tops[0] });
        check(cx, engine.unwrap_or(default));
    }
}

/// An expression that does not compile is reported as such, and no file is
/// opened to search for it.
#[gpui::test]
fn an_invalid_regex_reads_no_file_and_says_so(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..16).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let options = DiffSearchOptions {
        regex: true,
        ..DiffSearchOptions::default()
    };

    search_stream(cx, &view, "[", options);
    for _ in 0..5 {
        sync_store_snapshot(cx, &view);
    }

    let status = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.search_status(app)
    });
    assert_eq!(
        status,
        crate::view::components::QuickSearchStatus::InvalidRegex
    );
    assert_eq!(search_reads(cx, &view).1, 0, "no file is read for it");

    // The positive control: the same search with a valid expression reads.
    search_stream(cx, &view, "[a-z]", options);
    wait_for_search(cx, &view, paths.len());
}

/// The stream's label grows to name files once matches arrive. The bar
/// reserved that slot only then, so its width jumped as the user typed.
#[gpui::test]
fn the_stream_search_bar_keeps_its_width_while_results_arrive(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths = ["a.rs".to_string(), "b.rs".into()];
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    for path in &paths {
        super::previews::load_section(cx, &view, path, |diff| {
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.clone().into(),
                Some("old\n".into()),
                Some("needle\n".into()),
            ))));
        });
    }
    let edges = |cx: &mut VisualTestContext| {
        draw_and_drain_test_window(cx);
        let icon = cx
            .debug_bounds("diff_search_icon")
            .expect("the bar is open");
        let close = cx
            .debug_bounds("diff_search_close")
            .expect("the bar is open");
        (icon.left(), close.right())
    };

    search_stream(cx, &view, "", DiffSearchOptions::default());
    let empty = edges(cx);
    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_until(cx, "matches in both files", |cx| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.search_can_step() && stream.search_progress() == Some((2, true))
        })
    });
    assert!(matches!(
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.search_status(app)
        }),
        crate::view::components::QuickSearchStatus::Stream { .. }
    ));
    assert_eq!(edges(cx), empty);
}

/// Every session reply reaches the stream as a new state. The list is
/// rebuilt only when what it is read from changed: a search reading its
/// files one at a time must not rebuild the whole list once per file.
#[gpui::test]
fn session_replies_do_not_rebuild_the_file_list(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let paths: Vec<String> = (0..16).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(cx, &view, stream_state(&paths, "file_00.rs"));
    draw_and_drain_test_window(cx);
    let rebuilds = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.list_rebuilds()
        })
    };
    // Opening the first sessions has the store load the repository's
    // submodules, which the list does read: wait for that one rebuild.
    wait_until(cx, "the store to load what the list reads", |cx| {
        sync_store_snapshot(cx, &view);
        cx.update(|_, app| {
            let state = view.read(app).store.snapshot();
            matches!(
                state.repos[0].submodules,
                Loadable::Ready(_) | Loadable::Error(_)
            )
        })
    });
    sync_store_snapshot(cx, &view);
    let settled = rebuilds(cx);

    search_stream(cx, &view, "needle", DiffSearchOptions::default());
    wait_for_search(cx, &view, paths.len());

    assert_eq!(
        rebuilds(cx),
        settled,
        "reading {} files changed nothing the list is read from",
        paths.len()
    );
}
