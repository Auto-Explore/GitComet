use super::*;

#[gpui::test]
fn a_commit_patch_only_highlights_changed_lines_in_existing_files(
    test_cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::DiffLayout;

    let dir = repository_with_edits_of(3, [0, 0]);
    let base = CommitId(head(dir.path()).into());
    std::fs::write(dir.path().join("a.rs"), "a 0\na 1\na 2\nextra line\n").unwrap();
    std::fs::remove_file(dir.path().join("b.rs")).unwrap();
    std::fs::write(dir.path().join("c.rs"), "brand new line\n").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(
        dir.path(),
        &["commit", "-qm", "add, remove and extend files"],
    );
    let tip = CommitId(head(dir.path()).into());
    let (_dir, store, view, cx) = open_repository_in(test_cx, Arc::new(TestBackend), dir);
    let pane = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        host.create_diff_pane(
            &repository,
            DiffTarget::commit_range(base, Some(tip), None),
            DiffPaneOptions::default(),
            app,
        )
        .unwrap()
    });
    let (_, cx) = test_cx.add_window_view(|_, _| PaneHolder(pane.view()));
    settle(cx, &view, &store, "mixed commit patch", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    let renderer = hosted_renderer(cx, &pane);
    for (layout, wrap) in [
        (DiffLayout::Inline, false),
        (DiffLayout::Split, false),
        (DiffLayout::Split, true),
        (DiffLayout::Inline, true),
    ] {
        cx.update(|_, app| {
            pane.set_layout(layout, app);
            renderer.update(app, |diff, cx| diff.set_diff_word_wrap(wrap, cx));
        });
        crate::view::test_support::redraw(cx);
        let header = if layout == DiffLayout::Split {
            "collapsed_diff_split_left_hunk_shell"
        } else {
            "collapsed_diff_inline_hunk_shell"
        };
        assert!(
            cx.debug_bounds(header).is_some(),
            "{layout:?} uses the shared hunk header"
        );
        cx.update(|window, app| {
            let diff = renderer.read(app);
            let colors = diff.theme.colors;
            let markers = &diff.diff_scrollbar_markers_cache;
            assert_eq!(markers.len(), 1, "{layout:?} {markers:?}");
            assert_eq!(markers[0].kind, components::ScrollbarMarkerKind::Add);
            assert_eq!(markers, &diff.compute_diff_scrollbar_markers());
            assert_eq!(diff.diff_nav_entries().len(), 3, "{layout:?} wrap={wrap}");
            let region = if layout == DiffLayout::Split {
                crate::view::DiffTextRegion::SplitRight
            } else {
                crate::view::DiffTextRegion::Inline
            };
            let text_left = |prefix: &str| {
                diff.diff_text_hitboxes
                    .iter()
                    .find(|((_, side), row)| {
                        *side == region && row.painted_text.starts_with(prefix)
                    })
                    .unwrap_or_else(|| panic!("missing {prefix:?} in {layout:?}"))
                    .1
                    .bounds
                    .left()
            };
            assert_eq!(
                text_left("new file mode "),
                text_left("extra line"),
                "Git metadata shares the text gutter in {layout:?} wrap={wrap}"
            );
            rows::clear_diff_paint_log_for_tests();
            let _ = window.draw(app);
            let painted = rows::diff_paint_log_for_tests();
            let inserted = painted
                .iter()
                .find(|row| row.text.as_ref() == "extra line")
                .unwrap();
            assert!(
                inserted.highlights.iter().all(|(_, _, bg)| bg.is_none()),
                "an unpaired addition gets just the line tint"
            );
            let background = |text| {
                let row = painted
                    .iter()
                    .find(|row| row.text.as_ref() == text)
                    .unwrap_or_else(|| panic!("missing {text:?} in {layout:?}: {painted:?}"));
                row.row_bg.unwrap_or(colors.surface.canvas)
            };
            assert_eq!(
                background("brand new line"),
                colors.editor.background,
                "{layout:?}"
            );
            assert_eq!(background("b 1"), colors.editor.background, "{layout:?}");
            assert_eq!(
                background("extra line"),
                crate::theme::composite_over(
                    colors.editor.background,
                    colors.diff.added.background
                ),
                "{layout:?}"
            );
        });
    }
}

#[gpui::test]
fn deleted_files_annotate_the_lines_of_the_displayed_revision(test_cx: &mut gpui::TestAppContext) {
    let dir = repository_with_edits();
    let base = CommitId(head(dir.path()).into());
    std::fs::remove_file(dir.path().join("b.rs")).unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-qm", "delete b.rs"]);
    let tip = CommitId(head(dir.path()).into());
    let (_dir, store, view, cx) = open_repository_in(test_cx, Arc::new(TestBackend), dir);
    let pane = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        let mut policy = DiffPanePolicy::default();
        policy.blame = true;
        host.create_diff_pane(
            &repository,
            DiffTarget::commit(tip, "b.rs".into()),
            DiffPaneOptions {
                policy,
                ..Default::default()
            },
            app,
        )
        .unwrap()
    });
    let (_, cx) = test_cx.add_window_view(|_, _| PaneHolder(pane.view()));
    let renderer = hosted_renderer(cx, &pane);
    settle(cx, &view, &store, "the deleted file and its blame", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    cx.update(|_, app| {
        let lines = renderer.read(app).blame_render_ctx_for_test().unwrap();
        assert_eq!(lines.len(), 30);
        assert!(lines.iter().all(|line| line.commit_id == base.0));
    });
    let handle = cx.debug_bounds("annotate_resize_handle").unwrap();
    let at = point(handle.left() - px(100.0), handle.top() + px(8.0));
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    crate::view::test_support::redraw(cx);
    assert!(cx.update(|_, app| renderer.read(app).blame_annot_hover.is_some()));
}

#[gpui::test]
fn one_sided_hosted_comparisons_fill_the_pane_and_keep_line_actions(
    test_cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::DiffLayout;

    let (dir, store, view, cx) = open_repository(test_cx);
    let base = CommitId(head(dir.path()).into());
    std::fs::remove_file(dir.path().join("b.rs")).unwrap();
    std::fs::write(dir.path().join("added.mmd"), "graph TD\n A --> B\n").unwrap();
    std::fs::write(dir.path().join("added.md"), "# Added document\n").unwrap();
    std::fs::write(
        dir.path().join("new.rs"),
        "first new line\nsecond new line\n",
    )
    .unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-qm", "review changes"]);
    let tip = CommitId(head(dir.path()).into());
    let target =
        |path: &str| DiffTarget::commit_range(base.clone(), Some(tip.clone()), Some(path.into()));
    let clicks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (pane, list) = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        let clicked = clicks.clone();
        let pane = host
            .create_diff_pane(
                &repository,
                target("a.rs"),
                DiffPaneOptions {
                    layout: DiffLayout::Split,
                    on_gutter_click: Some(std::rc::Rc::new(move |side, line, _| {
                        clicked.borrow_mut().push((side, line))
                    })),
                    ..Default::default()
                },
                app,
            )
            .unwrap();
        let list = host
            .create_file_list(
                &repository,
                ChangeSource::comparison(base.clone(), Some(tip.clone()), Default::default()),
                |_, _, _| {},
                app,
            )
            .unwrap();
        (pane, list)
    });
    settle(cx, &view, &store, "hosted comparison", |cx| {
        cx.update(|_, app| !list.is_loading(app) && !pane.is_loading(app))
    });
    let mut list = Some(list);
    let (_, pane_cx) = test_cx.add_window_view(|_, _| PaneHolder(pane.view()));
    let id = pane_cx.update(|_, app| {
        pane.view()
            .downcast::<crate::view::hosted::diff_pane::DiffPaneView>()
            .unwrap()
            .read(app)
            .view_id()
    });
    for (layout, mode) in [
        (DiffLayout::Split, DiffViewMode::Split),
        (DiffLayout::Inline, DiffViewMode::Inline),
    ] {
        pane_cx.update(|_, app| pane.set_layout(layout, app));
        for (path, expected) in [
            ("new.rs", Some(DiffLineSide::New)),
            ("b.rs", Some(DiffLineSide::Old)),
            ("a.rs", None),
        ] {
            pane_cx.update(|_, app| pane.set_target(target(path), app));
            settle(pane_cx, &view, &store, path, |cx| {
                cx.update(|_, app| !pane.is_loading(app))
            });
            if let Some(list) = list.take() {
                drop(list);
                settle(pane_cx, &view, &store, "closed companion list", |_| {
                    store.snapshot().repos[0].change_lists.is_empty()
                });
            }
            crate::view::test_support::redraw(pane_cx);
            pane_cx.run_until_parked();
            assert_eq!(
                pane_cx.debug_bounds("diff_inline").is_some(),
                expected.is_none(),
                "{path} {layout:?}"
            );
            if let Some(side) = expected {
                let renderer = hosted_renderer(pane_cx, &pane);
                pane_cx.update(|_, app| {
                    let diff = renderer.read(app);
                    assert!(diff.diff_visible_len() > 0);
                    assert!(
                        diff.diff_scrollbar_markers_cache.is_empty(),
                        "{path} {layout:?}"
                    );
                    assert!(diff.compute_diff_scrollbar_markers().is_empty());
                });
                let bounds = pane_cx
                    .debug_bounds(selector(format!("hosted_diff_{id}_row_0")))
                    .expect("commentable row");
                let width = pane_cx.update(|window, _| window.viewport_size().width);
                assert!(
                    bounds.size.width > width * 0.9,
                    "{path} {layout:?}: {bounds:?}, viewport {width:?}"
                );
                click_with(
                    pane_cx,
                    selector(format!("hosted_diff_{id}_gutter_0")),
                    Default::default(),
                );
                pane_cx.run_until_parked();
                assert_eq!(clicks.borrow_mut().pop(), Some((side, 1)));
            } else {
                let renderer = hosted_renderer(pane_cx, &pane);
                pane_cx.update(|_, app| assert_eq!(renderer.read(app).diff_view, mode));
            }
        }
    }
    let renderer = hosted_renderer(pane_cx, &pane);
    pane_cx.update(|_, app| {
        renderer.update(app, |renderer, cx| {
            renderer.set_diff_content_mode(DiffContentMode::Collapsed, cx);
            for kind in [RenderedPreviewKind::Diagram, RenderedPreviewKind::Markdown] {
                renderer
                    .rendered_preview_modes
                    .set(kind, RenderedPreviewMode::Rendered);
            }
            cx.notify();
        })
    });
    for (path, body) in [
        ("added.mmd", "diff_diagram_single"),
        ("added.md", "diff_markdown_preview_container"),
    ] {
        pane_cx.update(|_, app| pane.set_target(target(path), app));
        settle(pane_cx, &view, &store, path, |cx| {
            cx.debug_bounds(body).is_some()
        });
        assert!(pane_cx.debug_bounds("diff_diagram_left").is_none());
        assert!(pane_cx.debug_bounds("diff_split").is_none());
        if path == "added.md" {
            pane_cx.update(|window, app| {
                renderer.update(app, |diff, cx| {
                    let preview = diff.diff_markdown.preview.ready().unwrap().clone();
                    let scroll = diff.diff_scroll.0.borrow().base_handle.clone();
                    assert!(
                        diff.markdown_diff_scrollbar_markers(&preview, &scroll, window, cx)
                            .is_empty()
                    );
                });
            });
        }
    }
}

#[gpui::test]
fn patch_snapshots_only_offer_split_when_there_are_two_sides(test_cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::Diff;
    use gitcomet_extension_api::DiffLayout;

    install_example(test_cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (root, cx) =
        test_cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let added = "diff --git a/new b/new\n--- /dev/null\n+++ b/new\n@@ -0,0 +1 @@\n+hello\n";
    let removed = "diff --git a/old b/old\n--- a/old\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
    let snapshot = |path: &str, patch: &str| {
        let target = DiffTarget::working_tree(path.into(), DiffArea::Unstaged);
        DiffSnapshot::from_patch(path, Diff::from_unified(target, patch))
    };
    let pane = cx.update(|_, app| {
        root.read(app)
            .extension_window
            .as_ref()
            .unwrap()
            .host()
            .create_snapshot_pane(
                snapshot("new", added),
                DiffPaneOptions {
                    layout: DiffLayout::Split,
                    ..Default::default()
                },
                app,
            )
            .unwrap()
    });
    let (_, cx) = test_cx.add_window_view(|_, _| PaneHolder(pane.view()));
    crate::view::test_support::redraw(cx);
    let renderer = hosted_renderer(cx, &pane);
    let range =
        DiffTarget::commit_range(CommitId("base".into()), Some(CommitId("tip".into())), None);
    let all = DiffSnapshot::from_patch(
        "changes",
        Diff::from_unified(range, &format!("{removed}{added}")),
    );
    for (next, single) in [
        (None, true),
        (Some(snapshot("old", removed)), true),
        (Some(all), true),
        (Some(DiffSnapshot::new("old", "", "existing file\n")), false),
    ] {
        if let Some(next) = next {
            cx.update(|_, app| pane.set_snapshot(next, app));
        }
        crate::view::test_support::redraw(cx);
        cx.update(|_, app| {
            let diff = renderer.read(app);
            assert_eq!(
                diff.diff_view == DiffViewMode::Inline,
                single,
                "{:?}",
                diff.rendered_diff_target()
            );
            assert_eq!(diff.requested_diff_view_mode(), DiffViewMode::Split);
            if single {
                assert!(diff.diff_visible_len() > 0);
                assert!(
                    diff.diff_text_hitboxes
                        .values()
                        .any(|row| matches!(row.painted_text.as_ref(), "hello" | "bye")),
                    "the snapshot must paint its patch even without separate file contents"
                );
                assert!(diff.diff_scrollbar_markers_cache.is_empty());
            }
        });
        assert_eq!(cx.debug_bounds("diff_view_toggle").is_none(), single);
    }
}
