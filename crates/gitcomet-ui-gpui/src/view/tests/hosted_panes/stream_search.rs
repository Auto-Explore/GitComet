//! Search over the diff stream, against real file content.

use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_state::model::{DiffSelectionMode, StreamScope};

/// A repository whose unstaged `a.rs` has two changed lines with "needle",
/// `b.rs` none and `c.rs` one.
fn repository_with_needles() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    for name in ["a.rs", "b.rs", "c.rs"] {
        std::fs::write(root.join(name), numbered(name, 12, None)).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    let edited = |name: &str, lines: &[(usize, &str)]| {
        let text: String = (0..12)
            .map(|n| match lines.iter().find(|(at, _)| *at == n) {
                Some((_, line)) => format!("{line}\n"),
                None => format!("{name} {n}\n"),
            })
            .collect();
        std::fs::write(root.join(name), text).unwrap();
    };
    edited("a.rs", &[(2, "first needle"), (9, "second needle")]);
    edited("b.rs", &[(5, "nothing to find")]);
    edited("c.rs", &[(4, "third needle")]);
    dir
}

fn stream_label(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) -> String {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.search_status(app).label().to_string()
    })
}

/// Shows `paths` as one unstaged stream with the first of them selected.
pub(super) fn stream_unstaged(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    store: &AppStore,
    paths: &[&str],
) {
    let mut state = (*store.snapshot()).clone();
    state.repos[0].status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: FileStatusKind::Modified,
                        conflict: None,
                        submodule: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    );
    state.repos[0].diff_state.diff_target = Some(DiffTarget::working_tree(
        paths[0].into(),
        DiffArea::Unstaged,
    ));
    state.repos[0].diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Unstaged,
    });
    state.diff_selection_mode = DiffSelectionMode::Stream;
    store.replace_snapshot_for_test(Arc::new(state));
    publish(cx, view, store.snapshot());
}

/// Opens the pane's search, as Ctrl/Cmd+F does, with `query`.
fn search_for(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    query: &'static str,
) {
    cx.update(|window, app| {
        let main_pane = view.read(app).main_pane.clone();
        assert!(main_pane.update(app, |pane, cx| pane.open_search_for_active_view(window, cx)));
        let renderer = view.read(app).diff_renderer.clone();
        renderer.update(app, |pane, cx| {
            pane.diff_search_query = query.into();
            cx.notify();
        });
    });
}

#[gpui::test]
fn stream_search_counts_every_file_and_steps_across_them(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    // The three files as one unstaged stream, `a.rs` selected.
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);

    search_for(cx, &view, "needle");
    settle(
        cx,
        &view,
        &store,
        "the search to read all three files",
        |cx| stream_label(cx, &view) == "3 in 2 files",
    );

    // A step is asked of the pane, which hands it to the stream.
    let step = |cx: &mut gpui::VisualTestContext, forward: bool, label: &str| {
        cx.update(|_, app| {
            let renderer = view.read(app).diff_renderer.clone();
            renderer.update(app, |pane, cx| {
                pane.diff_search_step(forward);
                cx.notify();
            });
        });
        settle(cx, &view, &store, label, |cx| {
            stream_label(cx, &view) == label
        });
    };
    step(cx, true, "1 of 3 in 2 files");
    step(cx, true, "2 of 3 in 2 files");
    // Past `a.rs`'s last match: over `b.rs`, which has none, into `c.rs`.
    step(cx, true, "3 of 3 in 2 files");
    // Past the last match of all: around to the first.
    step(cx, true, "1 of 3 in 2 files");
    // Back from the first: around to the last, in `c.rs`.
    step(cx, false, "3 of 3 in 2 files");
    // And back across the file boundary onto `a.rs`'s last match.
    step(cx, false, "2 of 3 in 2 files");

    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.clone();
        stream.update(app, |stream, cx| {
            stream.set_search(Some(("absent".into(), Default::default())), cx);
            stream.step_search(true, cx);
            assert!(
                stream
                    .loaded_renderers()
                    .iter()
                    .all(|renderer| { renderer.read(cx).diff_search_match_ix.is_none() })
            );
        });
    });
    search_for(cx, &view, "needle");
    settle(cx, &view, &store, "the original query", |cx| {
        stream_label(cx, &view) == "3 in 2 files"
    });

    // `a.rs` is staged away: its matches leave the count with it.
    let mut staged = (*store.snapshot()).clone();
    let Loadable::Ready(status) = &staged.repos[0].status else {
        panic!("the repository has a status");
    };
    let status = RepoStatus::clone(status);
    staged.repos[0].status = Loadable::Ready(
        RepoStatus {
            unstaged: Arc::new(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.path != Path::new("a.rs"))
                    .cloned()
                    .collect(),
            ),
            ..status
        }
        .into(),
    );
    staged.repos[0].diff_state.diff_target = None;
    store.replace_snapshot_for_test(Arc::new(staged));
    settle(cx, &view, &store, "the count to follow the list", |cx| {
        let label = stream_label(cx, &view);
        label == "1 in 1 file" || label == "1 of 1 in 1 file"
    });
}

/// A 1x1 PNG, and the same with another pixel.
const PNG_BEFORE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
const PNG_AFTER: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0xf8, 0xff,
    0x1f, 0x00, 0x03, 0x02, 0x01, 0xff, 0xe6, 0x77, 0x0b, 0xae, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A repository whose unstaged `a.png` changed and whose `b.rs` has one
/// changed line with "needle".
fn repository_with_a_picture_before_a_needle() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    std::fs::write(root.join("a.png"), PNG_BEFORE).unwrap();
    std::fs::write(root.join("b.rs"), numbered("b.rs", 12, None)).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    std::fs::write(root.join("a.png"), PNG_AFTER).unwrap();
    std::fs::write(root.join("b.rs"), "the needle\n").unwrap();
    dir
}

/// A picture loads its image and no text, so it never became searchable and
/// never counted as read: the search stopped at it and the files after it
/// were not searched. It has no text matches, and the search moves on.
#[gpui::test]
fn stream_search_reads_past_a_picture(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_a_picture_before_a_needle(),
    );
    stream_unstaged(cx, &view, &store, &["a.png", "b.rs"]);

    search_for(cx, &view, "needle");

    settle(
        cx,
        &view,
        &store,
        "the search to read the file after the picture",
        |cx| stream_label(cx, &view) == "1 in 1 file",
    );
}

/// The bar's previous and next follow the stream's matches. They were
/// enabled from the pane's own renderer, which holds none in a stream, so
/// the bar counted matches and offered no way to step to them.
#[gpui::test]
fn the_search_bars_next_steps_through_the_streams_matches(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    search_for(cx, &view, "needle");
    settle(cx, &view, &store, "the search to count", |cx| {
        stream_label(cx, &view) == "3 in 2 files"
    });

    let next = cx
        .debug_bounds("diff_search_next")
        .expect("the bar's next button");
    cx.simulate_click(next.center(), gpui::Modifiers::default());

    settle(cx, &view, &store, "the click to step to a match", |cx| {
        stream_label(cx, &view) == "1 of 3 in 2 files"
    });
}

#[gpui::test]
fn background_results_refresh_the_panes_bar_once_settled(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let notifications = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _observer = cx.update(|_, app| {
        let renderer = view.read(app).diff_renderer.clone();
        let stream = stream.clone();
        let notifications = notifications.clone();
        app.observe(&renderer, move |_, app| {
            let stream = stream.read(app);
            notifications.borrow_mut().push((
                stream.search_status(app).label().to_string(),
                stream.search_can_step(),
            ));
        })
    });
    search_for(cx, &view, "needle");
    settle(cx, &view, &store, "the search to finish", |cx| {
        stream_label(cx, &view) == "3 in 2 files"
    });
    assert!(
        notifications
            .borrow()
            .contains(&("3 in 2 files".to_string(), true))
    );
    // Other loads can have changed the state since it was last shown. Draw it
    // twice, so that what the change sets off is drawn as well.
    let shown = store.snapshot();
    publish(cx, &view, shown.clone());
    publish(cx, &view, shown.clone());
    notifications.borrow_mut().clear();
    cx.update(|_, app| stream.update(app, |_, cx| cx.notify()));
    publish(cx, &view, shown);
    assert!(
        notifications.borrow().is_empty(),
        "unchanged stream redraws leave the pane alone"
    );

    // Let the section receive a new text format while the parent still
    // shows the previous one. Only the child draws this frame.
    let first = cx.update(|_, app| stream.read(app).viewed_text_renderer().unwrap());
    cx.update(|_, app| first.update(app, |pane, _| pane.set_tab_size_override(Some(8))));
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    cx.update(|window, app| {
        stream.update(app, |stream, cx| {
            stream.set_state(store.snapshot(), cx);
            let _ = gpui::Render::render(stream, window, cx);
        });
        let pane = first.read(app);
        assert!(pane.text_format_status().is_some());
        assert_eq!(pane.effective_tab_size(), (8, "Chosen for this file"));
    });
    assert!(
        !notifications.borrow().is_empty(),
        "the format chip changed"
    );
}

#[gpui::test]
fn a_loaded_search_destination_waits_for_selection_before_revealing_the_hit(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, cx) =
        open_repository_of(cx, Arc::new(gitcomet_git_gix::GixBackend), 240, [1, 180]);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_content_mode(DiffContentMode::Full, cx)
        })
    });
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs"]);
    search_for(cx, &view, "edited");
    settle(cx, &view, &store, "both matches", |cx| {
        stream_label(cx, &view) == "2 in 2 files"
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    cx.update(|_, app| stream.update(app, |s, cx| s.step_search(true, cx)));
    settle(cx, &view, &store, "the first match", |cx| {
        stream_label(cx, &view) == "1 of 2 in 2 files"
    });
    let previous = store.snapshot();
    cx.update(|_, app| stream.update(app, |s, cx| s.step_search(true, cx)));
    publish(cx, &view, previous);
    cx.update(|_, app| {
        let stream = stream.read(app);
        let destination = stream
            .loaded_renderers()
            .into_iter()
            .find(|pane| {
                pane.read(app)
                    .rendered_diff_target()
                    .and_then(DiffTarget::file_path)
                    == Some(Path::new("b.rs"))
            })
            .expect("the next file is already loaded");
        assert_eq!(destination.read(app).diff_search_match_ix, None);
    });
    settle(
        cx,
        &view,
        &store,
        "the deep match in the second file",
        |cx| {
            cx.update(|_, app| {
                let stream = stream.read(app);
                stream.search_status(app).label().as_ref() == "2 of 2 in 2 files"
                    && stream.scroll_top() > stream.section_tops()[1] + gpui::px(100.0)
            })
        },
    );
}

/// A stream file's matches come from the search worker, as the pane's own
/// typing does: asking for them never scans the file in the frame that asks.
#[gpui::test]
fn a_stream_files_matches_come_from_the_search_worker(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    // `a.rs`, loaded and built.
    let first = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.loaded_renderers().first().cloned()
        })
    };
    settle(cx, &view, &store, "the first file to load", |cx| {
        first(cx).is_some_and(|renderer| {
            cx.update(|_, app| {
                let pane = renderer.read(app);
                pane.stream_file_loaded() && pane.change_stops_ready()
            })
        })
    });
    let renderer = first(cx).expect("the first file is loaded");
    let ask = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.stream_search_count(&"needle".into(), Default::default(), cx)
            })
        })
    };

    assert_eq!(
        ask(cx),
        None,
        "the worker has the file; nothing is scanned yet"
    );

    cx.run_until_parked();
    assert_eq!(ask(cx), Some(2), "its two matches, once the worker is done");
    let focused = cx.update(|_, app| renderer.read(app).diff_search_match_ix);
    assert_eq!(focused, None, "counting a file focuses no match");
}

/// A repository whose unstaged `wide.rs` has one changed line among lines
/// far wider than a split column.
fn repository_with_wide_lines(lines: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    let wide = |edited: Option<usize>| -> String {
        (0..lines)
            .map(|n| {
                let word = if Some(n) == edited {
                    "edited "
                } else {
                    "column "
                };
                format!("{}\n", word.repeat(120))
            })
            .collect()
    };
    std::fs::write(root.join("wide.rs"), wide(None)).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    std::fs::write(root.join("wide.rs"), wide(Some(5))).unwrap();
    dir
}

/// A split section's two columns scroll sideways together when the
/// preference says so; they used independent handles that nothing synced.
#[gpui::test]
fn a_split_sections_columns_scroll_sideways_together(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_wide_lines(12),
    );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_view_mode(DiffViewMode::Split, cx);
            this.set_diff_word_wrap(false, cx);
            this.set_diff_scroll_sync(DiffScrollSync::Both, cx);
        })
    });
    stream_unstaged(cx, &view, &store, &["wide.rs"]);
    let first = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.loaded_renderers().first().cloned()
        })
    };
    let distance = gpui::px(24.0);
    settle(cx, &view, &store, "both columns to be scrollable", |cx| {
        first(cx).is_some_and(|renderer| {
            cx.update(|_, app| {
                let pane = renderer.read(app);
                pane.change_stops_ready()
                    && [&pane.diff_scroll, &pane.diff_split_right_scroll]
                        .iter()
                        .all(|column| column.0.borrow().base_handle.max_offset().x >= distance)
            })
        })
    });
    let renderer = first(cx).expect("the first file is loaded");
    let columns = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = renderer.read(app);
            (
                pane.diff_scroll.0.borrow().base_handle.offset().x,
                pane.diff_split_right_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .x,
            )
        })
    };
    assert_eq!(columns(cx), (gpui::px(0.0), gpui::px(0.0)));

    // The left column is scrolled sideways.
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let handle = pane.diff_scroll.0.borrow().base_handle.clone();
            handle.set_offset(gpui::point(-distance, handle.offset().y));
            cx.notify();
        })
    });
    publish(cx, &view, store.snapshot());

    assert_eq!(
        columns(cx),
        (-distance, -distance),
        "the right column follows the left"
    );
}

#[gpui::test]
fn dragging_past_the_stream_scrolls_the_viewport_and_the_column(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_wide_lines(100),
    );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_view_mode(DiffViewMode::Inline, cx);
            this.set_diff_content_mode(DiffContentMode::Full, cx);
            this.set_diff_word_wrap(false, cx);
        })
    });
    stream_unstaged(cx, &view, &store, &["wide.rs"]);
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    settle(
        cx,
        &view,
        &store,
        "both axes to have a scroll range",
        |cx| {
            cx.update(|_, app| {
                stream
                    .read(app)
                    .viewed_text_renderer()
                    .is_some_and(|renderer| {
                        let pane = renderer.read(app);
                        pane.change_stops_ready()
                            && pane.stream_scroll().unwrap().max_offset().y > gpui::px(0.0)
                            && pane.diff_scroll.0.borrow().base_handle.max_offset().x
                                > gpui::px(0.0)
                    })
            })
        },
    );
    let (parent, column) = cx.update(|_, app| {
        let renderer = stream.read(app).viewed_text_renderer().unwrap();
        renderer.update(app, |pane, cx| {
            let parent = pane.stream_scroll().unwrap().clone();
            let column = pane.diff_scroll.0.borrow().base_handle.clone();
            let mouse = gpui::point(
                column.bounds().right() + gpui::px(20.0),
                parent.bounds().bottom() + gpui::px(20.0),
            );
            pane.diff_text_selecting = true;
            pane.begin_diff_text_scroll_tracking(mouse, cx);
            (parent, column)
        })
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(crate::kit::drag_autoscroll::DRAG_AUTOSCROLL_TICK);
    cx.run_until_parked();
    assert!(parent.offset().y < gpui::px(0.0));
    assert_eq!(parent.offset().x, gpui::px(0.0));
    assert!(column.offset().x < gpui::px(0.0));
    assert_eq!(column.offset().y, gpui::px(0.0));
}

/// A file on screen is edited on disk while the search is open: its count
/// follows the reloaded content, and the files that did not change keep
/// theirs.
#[gpui::test]
fn a_file_edited_on_screen_is_counted_again(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    search_for(cx, &view, "needle");
    settle(cx, &view, &store, "the search to count", |cx| {
        stream_label(cx, &view) == "3 in 2 files"
    });

    // A third needle in `a.rs`, and the watcher's report of the edit.
    let text: String = (0..12)
        .map(|n| match n {
            2 | 6 | 9 => "a needle\n".to_string(),
            _ => format!("a.rs {n}\n"),
        })
        .collect();
    std::fs::write(dir.path().join("a.rs"), text).unwrap();
    let mut change = gitcomet_state::msg::RepoExternalChange::Worktree;
    change.paths = gitcomet_state::msg::ChangedPaths::known(vec!["a.rs".into()]);
    store.dispatch(Msg::RepoExternallyChanged {
        repo_id: RepoId(1),
        change,
    });

    // Recounting focuses no match: nothing asked the stream to move.
    let top = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.scroll_top()
    });
    settle(cx, &view, &store, "the edited file's new count", |cx| {
        stream_label(cx, &view) == "4 in 2 files"
    });
    let after = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.scroll_top()
    });
    assert_eq!(after, top, "the recount scrolls nothing");
}

#[gpui::test]
fn staging_a_line_refreshes_the_live_section_without_a_monitor(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::DiffLineKind;
    let (dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_view_mode(DiffViewMode::Inline, cx);
            this.set_diff_engine(gitcomet_core::diff_engine::DiffEngine::LineByLine, cx);
        });
    });
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let first = cx.update(|_, app| stream.read(app).viewed_text_renderer().unwrap());
    let added = |cx: &mut gpui::VisualTestContext, expected: &[&str]| {
        cx.update(|_, app| {
            let pane = first.read(app);
            let Some(Loadable::Ready(diff)) = pane.rendered_patch_diff_loadable() else {
                return false;
            };
            pane.stream_file_loaded()
                && pane.change_stops_ready()
                && diff
                    .lines
                    .iter()
                    .filter(|row| row.kind == DiffLineKind::Add)
                    .map(|row| row.text.as_ref())
                    .eq(expected.iter().copied())
        })
    };
    settle(cx, &view, &store, "both edits", |cx| {
        added(cx, &["+first needle", "+second needle"])
    });
    let row = row_with_lines(&first, (None, Some(3)), cx);
    cx.update(|_, app| stage_row(&first, row, app));
    settle(cx, &view, &store, "only the remaining edit", |cx| {
        added(cx, &["+second needle"])
    });
    let index = staged(&dir);
    assert!(index.contains("+first needle"), "{index}");
    assert!(!index.contains("+second needle"), "{index}");
}

/// A reload keeps the rows it is about to replace on screen. A search asked
/// for the file's matches meanwhile waits for the reload, or it would count
/// the old rows and call the file read.
#[gpui::test]
fn a_reloading_stream_file_is_not_counted_from_its_old_rows(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    let first = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.loaded_renderers().first().cloned()
        })
    };
    settle(cx, &view, &store, "the first file to load", |cx| {
        first(cx).is_some_and(|renderer| {
            cx.update(|_, app| {
                let pane = renderer.read(app);
                pane.stream_file_loaded() && pane.change_stops_ready()
            })
        })
    });
    let renderer = first(cx).expect("the first file is loaded");
    let ask = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.stream_search_count(&"needle".into(), Default::default(), cx)
            })
        })
    };
    // Searched once, so the renderer holds the matches of the rows it has.
    ask(cx);
    cx.run_until_parked();
    assert_eq!(ask(cx), Some(2));

    // Every session reloads, as after an edit on disk.
    let reloading = |on: bool| {
        let mut state = (*store.snapshot()).clone();
        for session in Arc::make_mut(&mut state.repos[0].diff_sessions).values_mut() {
            session.diff_state.diff_reload_in_flight = on;
        }
        store.replace_snapshot_for_test(Arc::new(state));
    };
    reloading(true);
    publish(cx, &view, store.snapshot());
    assert_eq!(ask(cx), None, "the old rows are not counted");

    reloading(false);
    publish(cx, &view, store.snapshot());
    assert_eq!(ask(cx), Some(2), "the reload landed");
}

/// Escape in a focused section closes the pane's search over the stream. Run
/// on the section it cleared only that section's search, which the open bar
/// turned on again.
#[gpui::test]
fn escape_in_a_focused_file_closes_the_streams_search(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    stream_unstaged(cx, &view, &store, &["a.rs", "b.rs", "c.rs"]);
    search_for(cx, &view, "needle");
    settle(cx, &view, &store, "the search to count", |cx| {
        stream_label(cx, &view) == "3 in 2 files"
    });
    let focused = cx.update(|window, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        let first = stream
            .loaded_renderers()
            .first()
            .cloned()
            .expect("a.rs is live");
        let focus = first.read(app).diff_panel_focus_handle.clone();
        window.focus(&focus, app);
        focus
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, _| focused.is_focused(window)),
        "a.rs holds the focus"
    );
    let searching = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = view.read(app).diff_renderer.read(app).diff_search_active;
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            let sections = stream
                .loaded_renderers()
                .iter()
                .filter(|renderer| renderer.read(app).diff_search_active)
                .count();
            (pane, sections)
        })
    };
    let (pane, sections) = searching(cx);
    assert!(
        pane && sections > 0,
        "the stream is searched: {pane} {sections}"
    );

    cx.simulate_keystrokes("escape");

    settle(
        cx,
        &view,
        &store,
        "the pane's and every section's search to close",
        |cx| searching(cx) == (false, 0),
    );
}
