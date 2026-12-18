use super::*;
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::{Diff, FileDiffText};
use gpui::{Entity, TestAppContext, VisualTestContext};

fn painted_markers(cx: &mut VisualTestContext) -> Vec<f32> {
    let bar = cx.debug_bounds("diff_stream_scrollbar").unwrap();
    cx.update(|window, app| {
        let _ = window.draw(app);
        let scale = window.scale_factor();
        let mut positions = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let x = quad.bounds.left().0 / scale;
                x >= f32::from(bar.left())
                    && x < f32::from(bar.right())
                    && quad.bounds.size.width.0 == 2. * scale
            })
            .map(|quad| {
                (quad.bounds.top().0 / scale - f32::from(bar.top()) - 4.)
                    / (f32::from(bar.size.height) - 8.)
            })
            .collect::<Vec<_>>();
        positions.sort_by(f32::total_cmp);
        positions.dedup();
        positions
    })
}

fn load_edit(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    path: &str,
    count: usize,
    edit: usize,
) {
    let old = (0..count)
        .map(|ix| format!("row {ix}\n"))
        .collect::<String>();
    let new = old.replace(&format!("row {edit}\n"), &format!("row {edit} edited\n"));
    let line = edit + 1;
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line} +{line} @@\n-row {edit}\n+row {edit} edited\n"
    );
    previews::load_section(cx, view, path, |diff| {
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(
            diff.diff_target.clone().unwrap(),
            &patch,
        )));
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(old),
            Some(new),
        ))));
    });
}

#[gpui::test]
fn shared_scrollbar_tracks_full_sections_and_same_height_edits(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx)
        })
    });
    let second = "dir/0001.txt";
    load_edit(cx, &view, "dir/0000.txt", 6, 2);
    load_edit(cx, &view, second, 90, 75);
    wait_until(cx, "both edits ready", |cx| {
        cx.update(|_, app| {
            renderers_of(&view, app)
                .iter()
                .filter(|pane| !pane.read(app).diff_scrollbar_markers_cache.is_empty())
                .count()
                == 2
        })
    });
    let (_, tops) = stream_scroll(cx, &view);
    cx.update(|_, app| {
        for pane in renderers_of(&view, app) {
            let pane = pane.read(app);
            assert_eq!(pane.diff_view, DiffViewMode::Split);
            assert_eq!(
                pane.diff_scrollbar_markers_cache.len(),
                1,
                "{:?}",
                pane.diff_scrollbar_markers_cache
            );
        }
    });
    let heading = cx
        .debug_bounds("diff_stream_selected_heading")
        .unwrap()
        .size
        .height;
    let start = |ix: usize, row: f32, count: f32| {
        let body = tops[ix] + heading;
        (body + (tops[ix + 1] - body) * (row / count)) / tops[2]
    };
    let first = painted_markers(cx);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!((first[0] - start(0, 2., 6.)).abs() < 0.003);
    assert!((first[1] - start(1, 75., 90.)).abs() < 0.003);
    load_edit(cx, &view, second, 90, 14);
    wait_until(cx, "the second marker moves with the edit", |cx| {
        let markers = painted_markers(cx);
        markers.len() == 2 && (markers[1] - start(1, 14., 90.)).abs() < 0.003
    });
    assert_eq!(stream_scroll(cx, &view).1, tops);
    sections::choose_heading_action(cx, "diff_stream_section_collapsed_0");
    assert_eq!(painted_markers(cx).len(), 1);
    sections::choose_heading_action(cx, "diff_stream_section_full_0");
    assert_eq!(painted_markers(cx).len(), 2);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        })
    });
    wait_until(cx, "both removed and added inline rows are marked", |cx| {
        painted_markers(cx).len() == 4
    });
}

#[gpui::test]
fn wrapping_repositions_markers_and_scrolling_preserves_them(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0000.txt";
    let start = format!("{}\n", "wide line ".repeat(70)).repeat(30);
    let end = "narrow\n".repeat(40);
    previews::load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(format!("{start}old\n{end}")),
            Some(format!("{start}new\n{end}")),
        ))));
    });
    wait_until(cx, "unwrapped markers", |cx| {
        !painted_markers(cx).is_empty()
    });
    wait_for_marker_scan(cx, &view, 12, |_| {});
    let file_markers = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            renderers_of(&view, app)[0]
                .read(app)
                .diff_scrollbar_markers_cache
                .clone()
        })
    };
    let file_before = file_markers(cx);
    let (_, unwrapped_tops) = stream_scroll(cx, &view);
    let before = painted_markers(cx);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    wait_for_marker_scan(cx, &view, 12, |_| {});
    let after = painted_markers(cx);
    assert!(
        after[0] > before[0] * 1.5,
        "before {before:?}, after {after:?}"
    );
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(false, cx)));
    wait_for_marker_scan(cx, &view, 12, |_| {});
    assert_eq!(file_markers(cx), file_before);
    let (_, now) = stream_scroll(cx, &view);
    assert_eq!(now, unwrapped_tops);
    assert_eq!(painted_markers(cx), before);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    wait_for_marker_scan(cx, &view, 12, |_| {});
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[9]);
    assert!(cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .diff_stream
            .read(app)
            .loaded_sections()
            .iter()
            .all(|(ix, _)| *ix != 0)
    }));
    assert_eq!(painted_markers(cx), after);
    let paths = (0..12)
        .map(|ix| format!("dir/{ix:04}.txt"))
        .collect::<Vec<_>>();
    let counted = previews::counted_stream(&paths, FileStatusKind::Modified, 1);
    let mut state = (*cx.update(|_, app| view.read(app).store.snapshot())).clone();
    state.repos[0].uncommitted_line_stats = counted.repos[0].uncommitted_line_stats.clone();
    apply_state(cx, &view, Arc::new(state));
    assert_eq!(
        stream_scroll(cx, &view).1[1],
        tops[1],
        "measured height survives late line counts"
    );
    assert!(!painted_markers(cx).is_empty());
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_show_line_numbers(!root.diff_show_line_numbers, cx)
        })
    });
    draw_and_drain_test_window(cx);
    assert!(
        painted_markers(cx).is_empty(),
        "the old wrap width is stale"
    );
}

#[gpui::test]
fn replacing_wrapped_rows_repositions_an_edit_without_changing_the_height(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 2);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_word_wrap(true, cx)));
    let wide = format!("{}\n", "wide line ".repeat(80)).repeat(15);
    let narrow = "narrow\n".repeat(15);
    let replace = |cx: &mut VisualTestContext, before: &str, after: &str| {
        let path = "dir/0000.txt";
        previews::load_section(cx, &view, path, |diff| {
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                Some(format!("{before}old\n{after}")),
                Some(format!("{before}new\n{after}")),
            ))));
        });
    };
    replace(cx, &wide, &narrow);
    wait_until(cx, "wrapped lines before the edit", |cx| {
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start > 0.6)
    });
    let (_, tops) = stream_scroll(cx, &view);
    replace(cx, &narrow, &wide);
    wait_until(cx, "wrapped lines after the edit", |cx| {
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start < 0.3)
    });
    assert_eq!(stream_scroll(cx, &view).1, tops);
}

#[gpui::test]
fn rendered_markdown_markers_follow_the_drawn_block_in_a_later_section(cx: &mut TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "notes.md";
    apply_state(
        cx,
        &view,
        stream_state(&["first.png".into(), path.into()], "first.png"),
    );
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_word_wrap(false, cx);
        })
    });
    let intro = "# Header\n\n| item | count |\n|---|---|\n| a | 1 |\n\n";
    let replace = |cx: &mut VisualTestContext, tail: &str| {
        previews::load_section(cx, &view, path, |diff| {
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                Some(format!("{intro}{tail}\n")),
                Some(format!("{intro}An insertion.\n\n{tail}\n")),
            ))));
        });
    };
    replace(cx, "Short ending.");
    wait_until(cx, "rendered Markdown markers below the viewport", |cx| {
        let (_, tops) = stream_scroll(cx, &view);
        painted_markers(cx)
            .first()
            .is_some_and(|start| *start > tops[1] / tops[2])
    });
    let (_, short) = stream_scroll(cx, &view);
    let before = painted_markers(cx)[0];
    replace(
        cx,
        &"a paragraph long enough to wrap across many lines ".repeat(120),
    );
    wait_until(
        cx,
        "taller offscreen document with an earlier marker",
        |cx| {
            let (_, tops) = stream_scroll(cx, &view);
            tops[2] > short[2] + px(400.)
                && painted_markers(cx)
                    .first()
                    .is_some_and(|start| *start < before - 0.1)
        },
    );
    assert_eq!(stream_scroll(cx, &view).0, px(0.));
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1]);
    let check = |cx: &mut VisualTestContext| {
        wait_until(cx, "the rendered edit and scrollbar mark align", |cx| {
            let Some(edit) = cx.debug_bounds("markdown_preview_block_change_bar") else {
                return false;
            };
            let stream = cx.debug_bounds("diff_stream").unwrap();
            let (top, tops) = stream_scroll(cx, &view);
            let actual = (edit.top() - stream.top() + top) / tops[2];
            let markers = painted_markers(cx);
            markers.len() == 1 && (markers[0] - actual).abs() < 0.015
        });
    };
    check(cx);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Inline, cx)
        })
    });
    check(cx);
    cx.simulate_resize(gpui::size(px(1320.), px(650.)));
    check(cx);
    cx.simulate_resize(gpui::size(px(1850.), px(650.)));
    check(cx);
    let rendered = painted_markers(cx)[0];
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] + px(42.));
    sections::choose_heading_action(cx, "diff_stream_pinned_source_1");
    wait_until(cx, "source markers replace the rendered block", |cx| {
        cx.debug_bounds("diff_markdown_preview_document").is_none()
            && painted_markers(cx)
                .first()
                .is_some_and(|start| (*start - rendered).abs() > 0.1)
    });
}

fn wait_for_marker_scan(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    expected: usize,
    check_batch: impl Fn(&mut VisualTestContext),
) {
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let count =
        |cx: &mut VisualTestContext| cx.update(|_, app| stream.read(app).marker_sections().len());
    let mut previous = 0;
    while previous < expected {
        let progress = format!("the marker scan to advance past {previous} of {expected} files");
        wait_until(cx, &progress, |cx| {
            sync_store_snapshot(cx, view);
            check_batch(cx);
            count(cx) > previous
        });
        previous = count(cx);
    }
    assert_eq!(previous, expected);
}

fn changed_files<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    paths: &[String],
    old: &str,
    new_contents: impl Fn(&str) -> String,
) -> (Entity<GitCometView>, &'a mut VisualTestContext) {
    use crate::test_support::git;
    use gitcomet_core::services::GitBackend;

    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    for path in paths {
        std::fs::write(root.join(path), old).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    for path in paths {
        std::fs::write(root.join(path), new_contents(path)).unwrap();
    }

    let repo = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = (*previews::counted_stream(paths, FileStatusKind::Modified, 1)).clone();
    state.repos[0].spec = repo.spec().clone();
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_word_wrap(false, cx);
        })
    });
    let state = Arc::new(state);
    store.replace_snapshot_for_test(Arc::clone(&state));
    store.insert_repo_for_test(state.repos[0].id, repo);
    apply_state(cx, &view, state);
    (view, cx)
}

#[gpui::test]
fn full_stream_marks_distant_source_and_markdown_edits_before_scrolling(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut paths = (0..12)
        .map(|ix| format!("file_{ix:02}.txt"))
        .collect::<Vec<_>>();
    paths[11] = "file_11".into();
    paths.push("notes.md".into());
    let old = (0..90).map(|i| format!("line {i}\n")).collect::<String>();
    let new = old.replace("line 79\n", "a change at the end\n");
    let (view, cx) = changed_files(cx, root, &paths, &old, |path| {
        if path == "notes.md" {
            format!("{old}\n# Added heading\n")
        } else {
            new.clone()
        }
    });
    let store = cx.update(|_, app| view.read(app).store.clone());
    let live = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            view.read(app)
                .main_pane
                .read(app)
                .diff_stream
                .read(app)
                .loaded_sections()
        })
    };
    let initial = live(cx);
    assert!(initial.len() <= 3, "{initial:?}");
    wait_for_marker_scan(cx, &view, paths.len(), |cx| {
        let loaded = live(cx);
        assert!(loaded.len() <= initial.len() + 2, "{loaded:?}");
    });
    assert_eq!(live(cx), initial);
    let (top, tops) = stream_scroll(cx, &view);
    assert_eq!(top, px(0.));
    assert_eq!(
        selected_path(cx, &view).as_deref(),
        Some(Path::new(&paths[0]))
    );
    let starts = painted_markers(cx);
    assert_eq!(starts.len(), paths.len(), "{starts:?}");
    let total = tops[paths.len()];
    for (ix, &start) in starts.iter().enumerate() {
        assert!(
            start > tops[ix] / total && start < tops[ix + 1] / total,
            "{ix}: {start}, {tops:?}"
        );
    }
    assert!(starts[11] > (tops[11] + (tops[12] - tops[11]) * 0.8) / total);

    let replace = |cx: &mut VisualTestContext, contents: &[u8]| {
        std::fs::write(root.join(&paths[11]), contents).unwrap();
        let mut edited = (*store.snapshot()).clone();
        edited.repos[0].worktree_change_rev += 1;
        edited.repos[0].worktree_changed_paths =
            gitcomet_state::msg::ChangedPaths::known(vec![paths[11].clone().into()]);
        apply_state(cx, &view, Arc::new(edited));
    };
    replace(
        cx,
        old.replace("line 6\n", "a change at the start\n")
            .as_bytes(),
    );
    wait_until(cx, "the offscreen edit to move", |cx| {
        sync_store_snapshot(cx, &view);
        let moved = painted_markers(cx);
        moved.len() == paths.len()
            && moved[11] < (tops[11] + (tops[12] - tops[11]) * 0.2) / total
            && live(cx) == initial
    });
    assert_eq!(stream_scroll(cx, &view).0, top);
    assert_eq!(painted_markers(cx)[..11], starts[..11]);
    assert_eq!(painted_markers(cx)[12], starts[12]);

    replace(cx, &previews::png());
    wait_until(cx, "an offscreen file detected as a picture", |cx| {
        sync_store_snapshot(cx, &view);
        let (_, tops) = stream_scroll(cx, &view);
        tops[12] - tops[11] == cx.debug_bounds("diff_stream").unwrap().size.height
            && painted_markers(cx).len() == paths.len() - 1
            && live(cx) == initial
    });
    replace(cx, new.as_bytes());
    wait_until(cx, "the former picture to regain its source marker", |cx| {
        sync_store_snapshot(cx, &view);
        painted_markers(cx) == starts && live(cx) == initial
    });
}

#[gpui::test]
fn wrapped_marker_scans_match_the_drawn_rows_without_materializing_them(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(".gitattributes"),
        "7.txt whitespace=tabwidth=8\n",
    )
    .unwrap();
    let paths = (0..10).map(|i| format!("{i}.txt")).collect::<Vec<_>>();
    let wide = format!("{}\n", "a\tb\t".repeat(120)).repeat(9);
    let old = format!("{wide}old\n{}case only\n", "short\n".repeat(75));
    let (view, cx) = changed_files(cx, dir.path(), &paths, &old, |_| {
        old.replace("old\n", &format!("{}\n", "new ".repeat(180)))
            .replace("case only", "Case Only")
    });
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let target = 7;
    let renderer = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let stream = stream.read(app);
            stream
                .loaded_sections()
                .iter()
                .position(|(ix, _)| *ix == target)
                .map(|i| stream.loaded_renderers()[i].clone())
        })
    };
    for layout in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_diff_view_mode(layout, cx);
                root.set_diff_tab_size(2, cx);
                root.set_diff_case_mode(crate::view::DiffCaseMode::Ignore, cx);
                root.set_diff_word_wrap(true, cx);
            })
        });
        let background = std::cell::OnceCell::new();
        wait_for_marker_scan(cx, &view, paths.len(), |cx| {
            if let Some(pane) = renderer(cx) {
                background.get_or_init(|| pane);
            }
        });
        assert!(renderer(cx).is_none());
        cx.update(|_, app| {
            let pane = background.get().expect("offscreen renderer").read(app);
            assert!(pane.stream.marker_scan);
            assert_eq!(pane.effective_tab_size().0, 8);
            assert_eq!(pane.render_count, 0);
            assert!(pane.diff_wrap_visible_rows.is_empty());
        });
        let (offset, tops) = stream_scroll(cx, &view);
        assert_eq!(offset, px(0.));
        assert_eq!(
            tops[1],
            tops[2] - tops[1],
            "the adjacent section uses the same tab width"
        );
        assert!(
            tops[target + 1] - tops[target] > tops[target] - tops[target - 1],
            "{tops:?}"
        );
        let before = painted_markers(cx);
        assert!(before.len() >= paths.len(), "{before:?}");
        scroll_stream_to(cx, &view, tops[target]);
        wait_until(cx, "wrapped rows on screen", |cx| {
            sync_store_snapshot(cx, &view);
            renderer(cx).is_some_and(|pane| {
                cx.update(|_, app| {
                    let pane = pane.read(app);
                    pane.render_count > 0 && pane.diff_wrap_visible_rows.len() > 100
                })
            })
        });
        assert_eq!(stream_scroll(cx, &view).1, tops);
        assert_eq!(painted_markers(cx), before);
        assert!(cx.update(|_, app| {
            background
                .get()
                .unwrap()
                .read(app)
                .diff_scrollbar_markers_cache
                .is_empty()
        }));
        scroll_stream_to(cx, &view, px(0.));
    }
}

#[gpui::test]
fn failed_reads_finish_and_the_marker_scan_skips_ineligible_sections(cx: &mut TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut paths = (0..12)
        .map(|ix| format!("file_{ix:02}.txt"))
        .collect::<Vec<_>>();
    paths.extend(
        [
            "image.png",
            "large.txt",
            "missing.md",
            "new.txt",
            "removed.txt",
            "z.txt",
        ]
        .map(String::from),
    );
    let mut state = (*previews::counted_stream(&paths, FileStatusKind::Modified, 1)).clone();
    let repo = &mut state.repos[0];
    let Loadable::Ready(status) = &mut repo.status else {
        unreachable!()
    };
    let files = Arc::make_mut(&mut Arc::make_mut(status).unstaged);
    files[15].kind = FileStatusKind::Added;
    files[16].kind = FileStatusKind::Deleted;
    let Loadable::Ready(stats) = &mut repo.uncommitted_line_stats else {
        unreachable!()
    };
    Arc::make_mut(stats)
        .unstaged
        .get_mut(Path::new("large.txt"))
        .unwrap()
        .additions = Some(6_000);
    apply_state(cx, &view, Arc::new(state));
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Full, cx);
            root.set_diff_word_wrap(true, cx);
        })
    });
    wait_for_marker_scan(cx, &view, 14, |cx| {
        cx.update(|_, app| {
            let stream = stream.read(app);
            let extra = stream
                .loaded_sections()
                .into_iter()
                .filter(|(ix, _)| *ix >= 10)
                .collect::<Vec<_>>();
            assert!(extra.len() <= 1, "{extra:?}");
            assert!(
                extra.iter().all(|(ix, _)| matches!(ix, 10 | 11 | 14 | 17)),
                "{extra:?}"
            );
            if stream.marker_sections().len() == 14 {
                assert!(extra.is_empty());
            }
        })
    });
    let completed = cx.update(|_, app| stream.read(app).marker_sections());
    assert_eq!(completed, (0..12).chain([14, 17]).collect::<Vec<_>>());
    assert!(painted_markers(cx).is_empty());
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx)
        })
    });
    sync_store_snapshot(cx, &view);
    assert!(cx.update(|_, app| stream.read(app).marker_sections().is_empty()));
}

#[gpui::test]
fn a_preempted_marker_comparison_retries_after_yielding(cx: &mut TestAppContext) {
    crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::deterministic(), || {
        for promote in [false, true] {
            let (view, cx) = viewport::files(cx, 1);
            load_edit(cx, &view, "dir/0000.txt", 90, 50);
            let renderer = cx.update(|_, app| renderers_of(&view, app)[0].clone());
            let cancelled = cx.update(|_, app| {
                renderer.update(app, |pane, cx| {
                    pane.stream.marker_scan = true;
                    pane.diff_engine_default = DiffEngine::Difftastic;
                    pane.ensure_file_diff_cache(cx);
                    assert!(pane.file_diff_cache_inflight.is_some());
                    pane.file_diff_cancellation.cancel();
                    pane.file_diff_cache_seq
                })
            });
            cx.run_until_parked();
            cx.update(|_, app| {
                let pane = renderer.read(app);
                assert_eq!(pane.file_diff_cache_seq, cancelled);
                assert_eq!(pane.file_diff_cache_retry, Some(0));
                assert!(pane.stream.marker_scan);
                assert!(pane.file_diff_row_provider.is_none());
            });
            if promote {
                draw_and_drain_test_window(cx);
                assert!(!cx.update(|_, app| renderer.read(app).stream.marker_scan));
            } else {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(500));
            }
            cx.run_until_parked();
            let completed = cx.update(|_, app| {
                let pane = renderer.read(app);
                assert!(pane.file_diff_cache_seq > cancelled);
                assert!(pane.file_diff_cache_inflight.is_none());
                assert!(pane.file_diff_row_provider.is_some());
                assert!(!pane.file_diff_cancellation.is_cancelled());
                pane.file_diff_cache_seq
            });
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(500));
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, app| renderer.read(app).file_diff_cache_seq),
                completed
            );
        }
    });
}

#[gpui::test]
fn scrolling_into_a_background_file_reuses_its_session_and_search_takes_priority(
    cx: &mut TestAppContext,
) {
    let count = 34;
    let (view, cx) = viewport::files(cx, count);
    let renderer = diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.set_diff_engine_override(Some(DiffEngine::Difftastic), cx)
        });
    });
    draw_and_drain_test_window(cx);
    let stream = cx.update(|_, app| view.read(app).main_pane.read(app).diff_stream.clone());
    let background = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let stream = stream.read(app);
            let mut background = stream
                .loaded_sections()
                .into_iter()
                .zip(stream.loaded_renderers())
                .filter(|(_, renderer)| renderer.read(app).stream.marker_scan);
            let first = background.next();
            assert!(background.next().is_none());
            first
        })
    };
    assert!(background(cx).is_none());
    wait_until(cx, "background reads after the visible files", |cx| {
        sync_store_snapshot(cx, &view);
        background(cx).is_some()
    });
    let ((ix, session), renderer) = background(cx).unwrap();
    assert_eq!(cx.update(|_, app| renderer.read(app).render_count), 0);
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[ix]);
    cx.update(|_, app| {
        assert!(stream.read(app).loaded_sections().contains(&(ix, session)));
        assert!(!renderer.read(app).stream.marker_scan);
        assert!(renderer.read(app).render_count > 0);
    });
    search::search_stream(cx, &view, "needle", Default::default());
    draw_and_drain_test_window(cx);
    assert!(background(cx).is_none());
    search::wait_for_search(cx, &view, count);
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.update(|_, app| stream.read(app).marker_sections().len()),
        count
    );
    assert!(background(cx).is_none());
}

#[gpui::test]
fn missing_contents_do_not_mark_a_patch_hidden_by_a_notice(cx: &mut TestAppContext) {
    let (view, cx) = viewport::files(cx, 12);
    let path = "dir/0000.txt";
    load_edit(cx, &view, path, 90, 8);
    wait_until(cx, "first edit", |cx| !painted_markers(cx).is_empty());
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"
    );
    previews::load_section(cx, &view, path, |diff| {
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(
            diff.diff_target.clone().unwrap(),
            &patch,
        )));
        diff.diff_file = Loadable::Ready(None);
    });
    assert!(painted_markers(cx).is_empty());
}
