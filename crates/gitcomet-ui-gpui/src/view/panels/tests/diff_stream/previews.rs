use super::*;
use gitcomet_core::domain::{Diff, DiffPreviewTextSide, FileDiffImage, FileDiffText};

pub(super) fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 0, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

pub(super) fn load_section(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    path: &str,
    contents: impl FnOnce(&mut gitcomet_state::model::DiffState),
) {
    // Drawing queues the session on the store worker. Let its initial reads
    // finish before replacing the content so a late reply cannot overwrite it.
    let store = cx.update(|_, app| view.read(app).store.clone());
    wait_until(cx, &format!("the initial load of {path}"), |_| {
        store.snapshot().repos[0]
            .diff_sessions
            .values()
            .any(|session| {
                session.target.file_path() == Some(Path::new(path)) && !session.is_loading()
            })
    });
    let mut state = (*store.snapshot()).clone();
    let session = Arc::make_mut(&mut state.repos[0].diff_sessions)
        .values_mut()
        .find(|session| session.target.file_path() == Some(Path::new(path)))
        .expect("the section has a session");
    session.rev += 1;
    let diff = &mut session.diff_state;
    diff.diff_state_rev += 1;
    diff.diff_rev += 1;
    diff.diff_file_rev += 1;
    diff.diff_reload_in_flight = false;
    diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(session.target.clone(), "")));
    diff.diff_file = Loadable::NotLoaded;
    diff.diff_file_image = Loadable::NotLoaded;
    contents(diff);
    apply_state(cx, view, Arc::new(state));
    draw_and_drain_test_window(cx);
}

fn image_stream(
    cx: &mut gpui::TestAppContext,
    comparison: bool,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths: Vec<_> = (0..20).map(|ix| format!("shot_{ix:02}.png")).collect();
    let path = &paths[0];
    apply_state(cx, &view, stream_state(&paths, path));
    load_section(cx, &view, path, |diff| {
        diff.one_sided_side = (!comparison).then_some(DiffPreviewTextSide::New);
        diff.diff_file_image = Loadable::Ready(Some(Arc::new(FileDiffImage {
            path: path.into(),
            old: comparison.then(png),
            new: Some(png()),
            ..Default::default()
        })));
    });
    wait_until(cx, "the image preview to decode", |cx| {
        cx.update(|_, app| renderers_of(&view, app)[0].read(app).image_preview_active)
    });
    (view, cx)
}

#[gpui::test]
fn a_new_picture_has_a_viewport_and_the_wheel_scrolls_past_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = image_stream(cx, false);
    let viewport = cx.debug_bounds("image_viewport").expect("the new picture");
    let cell = cx.debug_bounds("diff_image_single").expect("one image");
    assert!(
        viewport.size.height > px(0.0),
        "{viewport:?} inside {cell:?}"
    );
    assert!(
        cell.bottom()
            <= cx.debug_bounds("diff_stream").unwrap().top() + stream_scroll(cx, &view).1[1]
    );
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-60.0))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
    });
    draw_and_drain_test_window(cx);
    assert!(stream_scroll(cx, &view).0 > px(0.0));
}

#[gpui::test]
fn a_zoomed_picture_pans_until_its_edge_then_scrolls_the_stream(cx: &mut gpui::TestAppContext) {
    let (view, cx) = image_stream(cx, false);
    cx.update(|_, app| {
        renderers_of(&view, app)[0].update(app, |pane, cx| {
            pane.image_zoom(crate::view::image_preview::Zoom::Scale(32.0), cx)
        });
    });
    draw_and_drain_test_window(cx);
    let position = cx.debug_bounds("image_viewport").unwrap().center();
    let wheel = |cx: &mut gpui::VisualTestContext, dy| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        draw_and_drain_test_window(cx);
        stream_scroll(cx, &view).0
    };
    assert_eq!(wheel(cx, -2048.0), px(0.0));
    assert!(wheel(cx, -60.0) > px(0.0));
}

#[gpui::test]
fn the_image_toolbar_operates_on_the_streams_comparison(cx: &mut gpui::TestAppContext) {
    let (view, cx) = image_stream(cx, true);
    for selector in [
        "image_sampling",
        "image_zoom",
        "image_native",
        "image_fit",
        "image_link",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    let link = cx.debug_bounds("image_link").unwrap();
    cx.simulate_click(link.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    for selector in ["image_pane_controls_0", "image_pane_controls_1"] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    cx.update(|_, app| {
        let renderers = renderers_of(&view, app);
        assert!(!renderers[0].read(app).image_preview_group.read(app).linked);
        assert!(renderers[1].read(app).image_preview_group.read(app).linked);
    });
}

#[gpui::test]
fn loading_pictures_does_not_change_the_stream_extent(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths: Vec<_> = (0..40).map(|ix| format!("shot_{ix:02}.png")).collect();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    let (_, tops) = stream_scroll(cx, &view);
    let offset = tops[20] + px(17.0);
    scroll_stream_to(cx, &view, offset);
    load_section(cx, &view, &paths[19], |diff| {
        diff.diff_file_image = Loadable::Ready(Some(Arc::new(FileDiffImage {
            path: paths[19].clone().into(),
            new: Some(png()),
            ..Default::default()
        })));
    });
    let (after, measured) = stream_scroll(cx, &view);
    assert_eq!(measured.last(), tops.last());
    assert_eq!(after, offset);
}

#[gpui::test]
fn a_picture_detected_by_its_bytes_keeps_its_viewport_after_unloading(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut paths: Vec<_> = (0..20).map(|ix| format!("shot_{ix:02}.png")).collect();
    paths[0] = "drawing".to_string();
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    load_section(cx, &view, &paths[0], |diff| {
        diff.content_image_target = diff.diff_target.clone();
        diff.diff_file_image = Loadable::Ready(Some(Arc::new(FileDiffImage {
            path: paths[0].clone().into(),
            new: Some(png()),
            ..Default::default()
        })));
    });
    wait_until(cx, "the image toolbar", |cx| {
        cx.debug_bounds("image_fit").is_some()
    });
    let (_, tops) = stream_scroll(cx, &view);
    assert_eq!(tops[1], tops[2] - tops[1]);
    scroll_stream_to(cx, &view, tops[12]);
    let (offset, after) = stream_scroll(cx, &view);
    assert_eq!(after[1], tops[1]);
    assert_eq!(offset, tops[12]);
}

#[gpui::test]
fn svg_and_diagram_headings_swap_their_own_preview_for_source(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    for (path, body, text) in [
        (
            "drawing.svg",
            "diff_image_container",
            String::from_utf8(image_diff_svg_fixture(80, 60, "red")).unwrap(),
        ),
        (
            "flow.mmd",
            "diff_diagram_container",
            "graph TD\n A-->B\n".to_string(),
        ),
    ] {
        apply_state(cx, &view, stream_state(&[path.into(), "z.rs".into()], path));
        load_section(cx, &view, path, |diff| {
            if path.ends_with(".svg") {
                diff.diff_file_image = Loadable::Ready(Some(Arc::new(FileDiffImage {
                    path: path.into(),
                    old: Some(image_diff_svg_fixture(80, 60, "blue")),
                    new: Some(text.as_bytes().to_vec()),
                    ..Default::default()
                })));
            }
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                Some("old\n".into()),
                Some(text),
            ))));
        });
        wait_until(cx, "a rendered comparison", |cx| {
            cx.debug_bounds(body)
                .is_some_and(|bounds| bounds.size.height > px(0.0))
        });
        if path.ends_with(".svg") {
            assert!(cx.debug_bounds("image_fit").is_some());
        }
        assert!(cx.debug_bounds("diff_stream_section_blame_0").is_none());
        let code = cx
            .debug_bounds("diff_stream_section_source_0")
            .expect("Code");
        cx.simulate_click(code.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
        assert!(cx.debug_bounds(body).is_none());
        assert!(cx.debug_bounds("image_fit").is_none());
        let blame = cx.debug_bounds("diff_stream_section_blame_0").unwrap();
        cx.simulate_click(blame.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
        let annotated = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| renderers_of(&view, app)[0].read(app).annotate_enabled)
        };
        assert!(annotated(cx));
        let preview = cx.debug_bounds("diff_stream_section_preview_0").unwrap();
        cx.simulate_click(preview.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
        assert!(cx.debug_bounds(body).is_some());
        assert!(!annotated(cx));
        let code = cx.debug_bounds("diff_stream_section_source_0").unwrap();
        cx.simulate_click(code.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
        assert!(annotated(cx));
    }
}

#[gpui::test]
fn markdown_keeps_the_last_code_block_above_the_next_heading(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "NOTES.md";
    cx.simulate_resize(gpui::size(px(1580.0), px(980.0)));
    apply_state(cx, &view, stream_state(&[path.into(), "z.rs".into()], path));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx);
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        });
    });
    let before = "# Build notes\n\n## Changes\n\nNew filenames and images.\n\n- Review\n- Merge\n";
    let after = "# Build notes\n\n## Changes\n\nNew filenames and **new images**.\n\n- Review\n- Merge\n- Publish\n\n```rust\nlet done = true;\n```\n";
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some(before.into()),
            Some(after.into()),
        ))));
    });
    let preview = cx.debug_bounds("diff_stream_section_preview_0").unwrap();
    cx.simulate_click(preview.center(), Modifiers::default());
    let code = "markdown_preview_code_shell_7";
    wait_until(cx, "last code block", |cx| cx.debug_bounds(code).is_some());
    for action in [
        None,
        Some("diff_stream_section_inline_0"),
        Some("diff_stream_section_split_0"),
    ] {
        if let Some(action) = action {
            let bounds = cx.debug_bounds(action).unwrap();
            cx.simulate_click(bounds.center(), Modifiers::default());
        }
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
        let last = cx.debug_bounds(code).expect("last code block");
        let stream = cx.debug_bounds("diff_stream").unwrap();
        let (scroll, tops) = stream_scroll(cx, &view);
        let next = stream.top() + tops[1] - scroll;
        assert!(
            last.bottom() + px(10.0) <= next,
            "{action:?} {last:?}, next {next:?}"
        );
    }
}

#[gpui::test]
fn markdown_can_switch_between_collapsed_source_and_a_flowing_preview(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "README.md";
    apply_state(cx, &view, stream_state(&[path.into(), "z.md".into()], path));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx)
        })
    });
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some("before\n".into()),
            Some(format!("# After\n\n{}\n\n", "Body text. ".repeat(50)).repeat(36)),
        ))));
    });
    let preview = cx
        .debug_bounds("diff_stream_section_preview_0")
        .expect("Preview from Collapsed");
    cx.simulate_click(preview.center(), Modifiers::default());
    wait_until(cx, "the rendered document", |cx| {
        cx.debug_bounds("diff_markdown_preview_document").is_some()
    });
    let stream = cx.debug_bounds("diff_stream").unwrap();
    wait_until(
        cx,
        "the next heading to meet the end of the document",
        |cx| {
            let document = cx.debug_bounds("diff_markdown_preview_document").unwrap();
            let (_, tops) = stream_scroll(cx, &view);
            (document.bottom() - stream.top() - tops[1]).abs() <= px(1.0)
        },
    );
    let document = cx.debug_bounds("diff_markdown_preview_document").unwrap();
    assert!(
        document.size.height > 4.0 * stream.size.height,
        "{document:?}"
    );
    assert!(cx.debug_bounds("diff_stream_section_blame_0").is_none());
    assert!(cx.debug_bounds("diff_stream_section_inline_0").is_some());
    cx.update(|_, app| {
        let sections = renderers_of(&view, app);
        assert!(
            sections[0]
                .read(app)
                .diff_markdown
                .change_extents
                .take()
                .is_empty()
        );
        assert_eq!(
            sections[0].read(app).effective_diff_content_mode(),
            DiffContentMode::Full
        );
        assert_eq!(
            sections[1].read(app).diff_content_mode,
            DiffContentMode::Collapsed
        );
    });
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(stream.right() - px(100.0), stream.center().y),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-60.0))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
    });
    draw_and_drain_test_window(cx);
    let (offset, tops) = stream_scroll(cx, &view);
    assert!(offset > px(0.0));
    let doc = cx.debug_bounds("diff_markdown_preview_document").unwrap();
    assert!((doc.bottom() + offset - stream.top() - tops[1]).abs() <= px(1.0));
    let text = cx
        .debug_bounds("diff_stream_pinned_source_0")
        .expect("Text");
    cx.simulate_click(text.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("diff_markdown_preview_document").is_none());
    assert!(cx.debug_bounds("diff_stream_pinned_blame_0").is_some());
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] - stream.size.height);
    let compact = cx.debug_bounds("diff_stream_pinned_collapsed_0").unwrap();
    cx.simulate_click(compact.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let (offset, tops) = stream_scroll(cx, &view);
    assert!(offset < tops[1], "the file being collapsed stays in view");
}

pub(super) fn counted_stream(
    paths: &[String],
    kind: FileStatusKind,
    additions: u32,
) -> Arc<AppState> {
    use gitcomet_core::domain::{LineStats, UncommittedLineStats};
    let mut state = (*stream_state(paths, &paths[0])).clone();
    let repo = &mut state.repos[0];
    if let Loadable::Ready(status) = &mut repo.status {
        for file in Arc::make_mut(&mut Arc::make_mut(status).unstaged) {
            file.kind = kind;
        }
    }
    repo.uncommitted_line_stats = Loadable::Ready(Arc::new(UncommittedLineStats {
        staged: Default::default(),
        unstaged: paths
            .iter()
            .map(|path| (path.into(), LineStats::from((Some(additions), Some(0)))))
            .collect(),
    }));
    Arc::new(state)
}

#[gpui::test]
fn reading_a_long_file_does_not_resize_every_unopened_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(
        cx,
        &view,
        counted_stream(&paths, FileStatusKind::Modified, 1),
    );
    draw_and_drain_test_window(cx);
    let (_, initial) = stream_scroll(cx, &view);
    load_section(cx, &view, &paths[0], |diff| {
        let unchanged = "same\n".repeat(1500);
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            paths[0].clone().into(),
            Some(unchanged.clone()),
            Some(format!("{unchanged}extra\n")),
        ))));
    });
    wait_until(cx, "first file measured", |cx| {
        stream_scroll(cx, &view).1[1] > initial[1]
    });
    let (_, measured) = stream_scroll(cx, &view);
    assert_eq!(measured[40] - measured[10], initial[40] - initial[10]);
}

#[gpui::test]
fn new_files_are_counted_once_even_in_collapsed_mode(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.rs")).collect();
    apply_state(
        cx,
        &view,
        counted_stream(&paths, FileStatusKind::Untracked, 1500),
    );
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_content_mode(DiffContentMode::Collapsed, cx)
        })
    });
    draw_and_drain_test_window(cx);
    let (_, initial) = stream_scroll(cx, &view);
    load_section(cx, &view, &paths[0], |diff| {
        diff.one_sided_side = Some(DiffPreviewTextSide::New);
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            paths[0].clone().into(),
            None,
            Some("same\n".repeat(1500)),
        ))));
    });
    wait_until(cx, "new file rows", |cx| {
        cx.update(|_, app| renderers_of(&view, app)[0].read(app).diff_visible_len() >= 1500)
    });
    let (_, measured) = stream_scroll(cx, &view);
    assert!(
        (initial[1] - measured[1]).abs() < px(40.0),
        "initial {:?} measured {:?}",
        initial[1],
        measured[1]
    );
}

#[gpui::test]
fn scrolling_up_from_a_picture_enters_the_end_of_an_untracked_file(cx: &mut gpui::TestAppContext) {
    check_picture_boundary(cx, "index.html", "line\n".repeat(1529));
}

#[gpui::test]
fn scrolling_up_into_tall_rendered_markdown_keeps_the_picture_heading_in_place(
    cx: &mut gpui::TestAppContext,
) {
    let paragraph = format!(
        "### Heading\n\n{}\n\n",
        "Read, compare and verify. ".repeat(18)
    );
    check_picture_boundary(cx, "article.md", paragraph.repeat(150));
}

fn check_picture_boundary(cx: &mut gpui::TestAppContext, path: &str, body: String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(path), &body).unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths = [path.to_string(), "shot.png".into(), "shot2.png".into()];
    let mut state = counted_stream(
        &paths,
        FileStatusKind::Untracked,
        body.lines().count() as u32,
    );
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.spec.workdir = dir.path().to_path_buf();
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        "shot.png".into(),
        DiffArea::Unstaged,
    ));
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    let (_, initial) = stream_scroll(cx, &view);
    load_section(cx, &view, &paths[0], |diff| {
        diff.one_sided_side = Some(DiffPreviewTextSide::New);
        diff.diff = Loadable::NotLoaded;
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            paths[0].clone().into(),
            None,
            Some(body),
        ))));
    });
    let markdown = path.ends_with(".md");
    if markdown {
        wait_until(
            cx,
            "rendered block estimates before the first scroll",
            |cx| stream_scroll(cx, &view).1[1] > initial[1] + px(1000.0),
        );
    }
    let (top, loaded) = stream_scroll(cx, &view);
    assert_eq!(top, loaded[1]);
    if !markdown {
        assert_eq!(loaded[1], initial[1], "the file above was never painted");
    }
    scroll_stream_to(cx, &view, top - px(180.0));
    wait_until(cx, "the previous file to render", |cx| {
        if markdown {
            cx.debug_bounds("diff_markdown_preview_document").is_some()
        } else {
            cx.debug_bounds("diff_stream_pinned_blame_0").is_some()
        }
    });
    draw_and_drain_test_window(cx);
    let (top, measured) = stream_scroll(cx, &view);
    assert!(
        (measured[1] - top - px(180.0)).abs() <= px(1.0),
        "{measured:?} at {top:?}"
    );
    if markdown {
        cx.simulate_resize(gpui::size(px(1040.0), px(860.0)));
        draw_and_drain_test_window(cx);
        let (top, resized) = stream_scroll(cx, &view);
        assert!(resized[1] > measured[1]);
        assert!(
            (resized[1] - top - px(180.0)).abs() <= px(1.0),
            "{resized:?} at {top:?}"
        );
    }
}

#[gpui::test]
fn markdown_approval_survives_scrolling_but_not_policy_changes(cx: &mut gpui::TestAppContext) {
    use crate::view::RemoteMarkdownImagePolicy::{AskBeforeLoading, NeverLoad};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths: Vec<_> = (0..40).map(|ix| format!("file_{ix:02}.md")).collect();
    let url = "https://example.invalid/icon.png";
    let policy = |cx: &mut gpui::VisualTestContext, next| {
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_remote_markdown_image_policy(next, cx)
            });
        });
        draw_and_drain_test_window(cx);
    };
    policy(cx, AskBeforeLoading);
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    load_section(cx, &view, &paths[0], |_| {});
    cx.update(|_, app| {
        let first = renderers_of(&view, app)[0].clone();
        first.update(app, |pane, cx| {
            pane.approve_remote_markdown_image(url.into(), cx)
        });
    });
    for changed in [false, true] {
        let (_, tops) = stream_scroll(cx, &view);
        scroll_stream_to(cx, &view, tops[30]);
        cx.update(|_, app| {
            assert!(renderers_of(&view, app).iter().all(|renderer| {
                renderer
                    .read(app)
                    .remote_markdown_images
                    .approved_urls
                    .is_empty()
            }));
        });
        if changed {
            policy(cx, NeverLoad);
            policy(cx, AskBeforeLoading);
        }
        scroll_stream_to(cx, &view, px(0.0));
        load_section(cx, &view, &paths[0], |_| {});
        cx.update(|_, app| {
            let first = renderers_of(&view, app)[0].clone();
            let approved = &first.read(app).remote_markdown_images.approved_urls;
            assert_eq!(approved.contains(url), !changed);
        });
    }
}

#[gpui::test]
fn markdown_approval_follows_the_image_policy_for_live_sections(cx: &mut gpui::TestAppContext) {
    use crate::view::RemoteMarkdownImagePolicy;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let set_policy = |cx: &mut gpui::VisualTestContext, policy| {
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_remote_markdown_image_policy(policy, cx)
            })
        });
        draw_and_drain_test_window(cx);
    };
    set_policy(cx, RemoteMarkdownImagePolicy::AskBeforeLoading);
    let path = "README.md";
    apply_state(cx, &view, stream_state(&[path.into(), "z.md".into()], path));
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            Some("old\n".into()),
            Some("![Image](https://example.invalid/icon.png)\n".into()),
        ))));
    });
    wait_until(cx, "approval for this Markdown file", |cx| {
        cx.debug_bounds("diff_stream_section_load_images_0")
            .is_some()
    });
    assert!(
        cx.debug_bounds("diff_stream_section_load_images_1")
            .is_none()
    );
    set_policy(cx, RemoteMarkdownImagePolicy::NeverLoad);
    assert!(
        cx.debug_bounds("diff_stream_section_load_images_0")
            .is_none()
    );
}

#[gpui::test]
fn an_added_markdown_document_opens_at_its_heading_without_switching_modes(
    cx: &mut gpui::TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let markdown = "# Introduction\n\nA paragraph.\n\n".repeat(90);
    std::fs::write(dir.path().join("new.md"), &markdown).unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths = ["a.rs".to_string(), "new.md".into(), "shot.png".into()];
    let mut state = counted_stream(&paths, FileStatusKind::Untracked, 360);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.spec.workdir = dir.path().to_path_buf();
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        "new.md".into(),
        DiffArea::Unstaged,
    ));
    apply_state(cx, &view, state);
    draw_and_drain_test_window(cx);
    load_section(cx, &view, &paths[1], |diff| {
        diff.one_sided_side = Some(DiffPreviewTextSide::New);
        diff.diff = Loadable::NotLoaded;
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            paths[1].clone().into(),
            None,
            Some(markdown),
        ))));
    });
    wait_until(
        cx,
        "first row of rendered Markdown below a long diff",
        |cx| cx.debug_bounds("markdown_preview_row_box_0").is_some(),
    );
    let (offset, tops) = stream_scroll(cx, &view);
    assert_eq!(offset, tops[1]);
    assert!(cx.debug_bounds("diff_stream_section_source_1").is_some());
}

#[gpui::test]
fn whole_markdown_files_use_one_margin_bar_without_tinting_the_blocks(
    cx: &mut gpui::TestAppContext,
) {
    let path = "README.md";
    let content = "# Title\n\nText.\n\n| Key | Value |\n| --- | --- |\n| A | B |\n";
    for side in [DiffPreviewTextSide::Old, DiffPreviewTextSide::New] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        apply_state(cx, &view, stream_state(&[path.into(), "z.md".into()], path));
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                root.set_diff_content_mode(DiffContentMode::Full, cx);
                root.set_diff_view_mode(DiffViewMode::Inline, cx);
            })
        });
        load_section(cx, &view, path, |diff| {
            diff.one_sided_side = Some(side);
            diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
                path.into(),
                (side == DiffPreviewTextSide::Old).then(|| content.into()),
                (side == DiffPreviewTextSide::New).then(|| content.into()),
            ))));
        });
        if let Some(preview) = cx.debug_bounds("diff_stream_section_preview_0") {
            cx.simulate_click(preview.center(), Modifiers::default());
        }
        wait_until(cx, "rendered one-sided Markdown", |cx| {
            cx.debug_bounds("markdown_preview_row_box_0").is_some()
        });
        assert!(
            cx.debug_bounds("markdown_preview_change_bar").is_some(),
            "{side:?}"
        );
        assert!(
            cx.debug_bounds("markdown_preview_block_change_bar")
                .is_none()
        );
        cx.update(|window, app| {
            let _ = window.draw(app);
            let theme = renderers_of(&view, app)[0].read(app).theme;
            let tint = match side {
                DiffPreviewTextSide::New => crate::theme::with_alpha(
                    theme.colors.status.success.foreground,
                    if theme.is_dark { 0.18 } else { 0.12 },
                ),
                DiffPreviewTextSide::Old => crate::theme::with_alpha(
                    theme.colors.status.danger.foreground,
                    if theme.is_dark { 0.16 } else { 0.10 },
                ),
            };
            assert!(
                !window.painted_quads().iter().any(|quad| {
                    quad.background == tint.into() && quad.bounds.size.width.0 > 100.0
                }),
                "{side:?}"
            );
        });
    }
}

#[gpui::test]
fn the_viewed_file_supplies_the_bottom_bars_text_tools(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileDiffTextSource;
    use gitcomet_core::text_format::{LineEndingStats, SideTextFormat};
    let dir = tempfile::tempdir().unwrap();
    let source = |name: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("{name}\n")).unwrap();
        FileDiffTextSource::new(path).with_format(SideTextFormat::utf8(LineEndingStats {
            lf: 1,
            ..Default::default()
        }))
    };
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "file.txt";
    apply_state(
        cx,
        &view,
        stream_state(&[path.into(), "shot.png".into(), "shot2.png".into()], path),
    );
    load_section(cx, &view, path, |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new_sources(
            path.into(),
            Some(source("old.txt")),
            Some(source("new.txt")),
        ))));
    });
    let tools = cx
        .debug_bounds("text_format_strip")
        .expect("the viewed file has encoding, line ending and tab controls");
    let bar = cx.debug_bounds("diff_bottom_bar").unwrap();
    assert!(bar.contains(&tools.center()));
    let (_, tops) = stream_scroll(cx, &view);
    scroll_stream_to(cx, &view, tops[1] + px(1.0));
    assert!(cx.debug_bounds("text_format_strip").is_none());
}

#[gpui::test]
fn a_narrow_heading_offers_the_same_actions_in_a_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let path = "folder/with/a/long/path/somefile.rs";
    apply_state(cx, &view, stream_state(&[path.into(), "z.rs".into()], path));
    cx.simulate_resize(gpui::size(px(1040.0), px(900.0)));
    draw_and_drain_test_window(cx);
    let stream = cx.debug_bounds("diff_stream").unwrap();
    let menu = cx.debug_bounds("diff_stream_section_view_0").expect("View");
    assert!(stream.contains(&menu.center()));
    cx.simulate_click(menu.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let inline = cx.debug_bounds("context_menu_inline").expect("Inline");
    assert!(cx.debug_bounds("context_menu_collapsed").is_some());
    assert!(cx.debug_bounds("context_menu_blame").is_some());
    cx.simulate_click(inline.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let renderers = renderers_of(&view, app);
        assert_eq!(renderers[0].read(app).diff_view, DiffViewMode::Inline);
        assert_eq!(renderers[1].read(app).diff_view, DiffViewMode::Split);
    });
}

#[gpui::test]
fn search_reads_a_rendered_document_below_the_viewport(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let paths = [
        "first.png".to_string(),
        "second.png".into(),
        "third.md".into(),
    ];
    apply_state(cx, &view, stream_state(&paths, &paths[0]));
    load_section(cx, &view, &paths[2], |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            paths[2].clone().into(),
            Some("old\n".into()),
            Some("# Heading\n\n**needle**\n".into()),
        ))));
    });
    super::search::search_stream(cx, &view, "needle", Default::default());
    wait_until(cx, "a match in the third file", |cx| {
        cx.update(|_, app| {
            let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
            stream.search_can_step() && stream.search_progress() == Some((3, true))
        })
    });
    assert_eq!(stream_scroll(cx, &view).0, px(0.0));
}
