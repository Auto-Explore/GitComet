use super::*;
use palette::IntoColor;

#[gpui::test]
fn worktree_preview_ready_rows_preserve_trailing_empty_line(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let preview_path = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_trailing_empty_row.rs",
        std::process::id()
    ));
    let preview_lines = Arc::new(vec!["alpha".to_string(), "beta".to_string()]);
    let preview_text = "alpha\nbeta\n";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_lines = Arc::clone(&preview_lines);
            let preview_path = preview_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(pane.worktree_preview_line_count(), Some(3));
        assert_eq!(pane.worktree_preview_line_starts.as_ref(), &[0, 6, 11]);
        assert_eq!(pane.worktree_preview_line_text(0).as_deref(), Some("alpha"));
        assert_eq!(pane.worktree_preview_line_text(1).as_deref(), Some("beta"));
        assert_eq!(pane.worktree_preview_line_text(2).as_deref(), Some(""));
    });
}

#[gpui::test]
fn short_file_preview_uses_the_space_below_eof_for_selection_and_menu(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(903);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_file_preview_below_eof",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_below_eof.rs");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines = Arc::new(vec!["alpha".to_string(), "beta".to_string()]);
    let preview_text = "alpha\nbeta";

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create below-EOF preview workdir");
    std::fs::write(&preview_abs_path, preview_text).expect("write below-EOF preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    draw_and_drain_test_window(cx);

    let empty_space = cx
        .debug_bounds("diff_text_empty_space_Inline")
        .unwrap_or_else(|| {
            let snapshot = cx.update(|_window, app| {
                let pane = view.read(app).diff_renderer.read(app);
                let scroll = pane.worktree_preview_scroll.0.borrow();
                (
                    pane.is_file_preview_active(),
                    pane.worktree_preview_line_count(),
                    scroll.last_item_size,
                    scroll.base_handle.offset(),
                    pane.diff_text_hitboxes.keys().copied().collect::<Vec<_>>(),
                )
            });
            panic!("short file preview should expose a below-EOF surface: {snapshot:?}")
        });
    assert!(empty_space.size.height > px(20.0));
    let below_eof = empty_space.center();
    let target = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        0,
        DiffTextRegion::Inline,
        1..4,
        "first preview row drag target",
    );

    cx.simulate_mouse_down(below_eof, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(below_eof, MouseButton::Left, Modifiers::default());
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let eof = DiffTextPos {
            source_visible_ix: 1,
            region: DiffTextRegion::Inline,
            offset: "beta".len(),
        };
        assert_eq!(pane.diff_text_anchor, Some(eof));
        assert_eq!(pane.diff_text_head, Some(eof));
    });

    cx.simulate_mouse_down(below_eof, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(target, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::default());
    let selection_before_menu = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.diff_text_has_selection());
        (pane.diff_text_anchor, pane.diff_text_head)
    });

    cx.simulate_mouse_down(below_eof, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(below_eof, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            (pane.diff_text_anchor, pane.diff_text_head)
        }),
        selection_before_menu,
        "the read-only menu should preserve the existing text selection"
    );
    assert_eq!(
        cx.update(|_window, app| view.read(app).active_context_menu_invoker.clone()),
        Some("diff_editor_menu".into())
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup below-EOF preview fixture");
}

/// Show `lines` as a ready file preview of an added file. Returns the fixture
/// directory for the test to remove.
fn show_file_preview_lines(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    fixture_name: &str,
    lines: &[&str],
) -> std::path::PathBuf {
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_{fixture_name}",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_clicks.rs");
    let preview_abs_path = workdir.join(&file_rel);
    let source = lines.join("\n");
    let preview_lines = Arc::new(
        lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>(),
    );

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview fixture workdir");
    std::fs::write(&preview_abs_path, &source).expect("write preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, preview_lines, source.len(), cx);
            });
        });
    });
    workdir
}

fn copied_preview_selection(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> Option<String> {
    let renderer = diff_renderer(cx, view);
    cx.update(|window, app| {
        renderer.update(app, |pane, cx| {
            pane.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx)
        });
    });
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// A drag held after a double or triple click grows the selection by whole
/// words or lines, and keeps the clicked one whichever way it goes.
#[gpui::test]
fn file_preview_multi_click_drag_extends_by_word_and_line(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = show_file_preview_lines(
        cx,
        &view,
        gitcomet_state::model::RepoId(9021),
        "file_preview_multi_click_drag",
        &["alpha_beta = gamma;", "second line here;", "third = value;"],
    );
    let point_over = |cx: &mut gpui::VisualTestContext, row: usize, offsets| {
        wait_for_diff_text_click_position_for_offset_range(
            cx,
            &view,
            row,
            DiffTextRegion::Inline,
            offsets,
            "file preview drag hitbox",
        )
    };
    let gamma = point_over(cx, 0, 14..17);
    let line = point_over(cx, 1, 8..10);
    let value = point_over(cx, 2, 9..12);
    let hold = |cx: &mut gpui::VisualTestContext, position, click_count| {
        cx.simulate_mouse_move(position, None, Modifiers::default());
        cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
    };
    let drag_to = |cx: &mut gpui::VisualTestContext, position| {
        cx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
    };
    let release = |cx: &mut gpui::VisualTestContext, position, click_count| {
        cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
        });
    };

    hold(cx, line, 2);
    assert_eq!(copied_preview_selection(cx, &view).as_deref(), Some("line"));
    drag_to(cx, value);
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("line here;\nthird = value")
    );
    drag_to(cx, gamma);
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("gamma;\nsecond line")
    );
    release(cx, gamma, 2);
    cx.simulate_mouse_move(value, None, Modifiers::default());
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("gamma;\nsecond line"),
        "a move after the release is no drag"
    );

    hold(cx, line, 3);
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("second line here;")
    );
    drag_to(cx, value);
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("second line here;\nthird = value;")
    );
    drag_to(cx, gamma);
    assert_eq!(
        copied_preview_selection(cx, &view).as_deref(),
        Some("alpha_beta = gamma;\nsecond line here;")
    );
    release(cx, gamma, 3);

    std::fs::remove_dir_all(&workdir).expect("cleanup preview drag fixture");
}

#[gpui::test]
fn file_preview_text_multi_clicks_select_word_then_line(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = show_file_preview_lines(
        cx,
        &view,
        gitcomet_state::model::RepoId(902),
        "file_preview_multi_clicks",
        &["alpha_beta = gamma;"],
    );

    let expected_line = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.diff_text_line_for_region(0, DiffTextRegion::Inline)
            .to_string()
    });
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        0,
        DiffTextRegion::Inline,
        1..5,
        "file preview multi-click hitbox",
    );
    let expected_word = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let offset = pane
            .diff_text_offset_for_position(0, DiffTextRegion::Inline, click)
            .expect("expected file-preview diff text offset");
        let word_range = crate::text_selection::token_range_for_offset(&expected_line, offset);
        expected_line[word_range].to_string()
    });

    simulate_counted_click(cx, click, 2);
    cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx)
        });
    });
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected_word)
    );

    simulate_counted_click(cx, click, 3);
    cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx)
        });
    });
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected_line)
    );

    simulate_counted_click(cx, click, 1);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            !pane.diff_text_has_selection(),
            "single click should clear the file preview text selection"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup preview multi-click fixture");
}

#[gpui::test]
fn file_preview_renders_scrollable_syntax_highlighted_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(1);
    let workdir = std::env::temp_dir().join(format!("gitcomet_ui_test_{}", std::process::id()));
    let file_rel = std::path::PathBuf::from("preview.rs");
    let lines: Arc<Vec<String>> = Arc::new(
        (0..300)
            .map(|_| {
                "fn main() { let x = 1; } // this line is intentionally long to force horizontal overflow in preview rows........................................".to_string()
            })
            .collect(),
    );
    let preview_text = lines.join("\n");

    // Create the file on disk so is_file_preview_active() can detect it.
    let _ = std::fs::create_dir_all(&workdir);
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write preview fixture file");

    // Push state through the model first; the observer will clear stale
    // worktree_preview on diff-target change.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    // Set preview data in a separate update so it runs after the observer
    // has cleared the stale preview state.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let workdir = workdir.clone();
            let file_rel = file_rel.clone();
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    workdir.join(&file_rel),
                    lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "file preview first visible row syntax cache",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            let max_offset = pane
                .worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .max_offset();
            max_offset.y > px(0.0)
                && max_offset.x > px(0.0)
                && pane
                    .worktree_preview_segments_cache_get(0)
                    .is_some_and(|styled| !styled.highlights.is_empty())
        },
        |pane| {
            let max_offset = pane
                .worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .max_offset();
            let row_cache = pane
                .worktree_preview_segments_cache_get(0)
                .map(styled_debug_info_with_styles);
            format!(
                "max_offset={max_offset:?} style_epoch={} cache_path={:?} row_cache={row_cache:?}",
                pane.worktree_preview_style_cache_epoch, pane.worktree_preview_segments_cache_path,
            )
        },
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

#[gpui::test]
fn html_file_preview_renders_injected_javascript_and_css_from_real_document(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(75);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_html_preview_injections",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_injections.html");
    let preview_abs_path = workdir.join(&file_rel);
    let script_line = "const previewValue = 7;";
    let style_line = "color: red;";
    let script_line_ix = 1usize;
    let style_line_ix = 4usize;
    let lines: Arc<Vec<String>> = Arc::new(vec![
        "<script>".to_string(),
        script_line.to_string(),
        "</script>".to_string(),
        "<style>".to_string(),
        style_line.to_string(),
        "</style>".to_string(),
    ]);
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create HTML preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write HTML preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, preview_text.len(), cx);
            });
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "HTML preview injected syntax render",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Html)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(script_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == script_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                            && highlights_include_range(styled.highlights.as_ref(), 21..22)
                    })
                && pane
                    .worktree_preview_segments_cache_get(style_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == style_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                    })
        },
        |pane| {
            let script_cached = pane
                .worktree_preview_segments_cache_get(script_line_ix)
                .map(styled_debug_info);
            let style_cached = pane
                .worktree_preview_segments_cache_get(style_line_ix)
                .map(styled_debug_info);
            format!(
                "active={} preview_path={:?} language={:?} prepared={:?} script_cached={script_cached:?} style_cached={style_cached:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup HTML preview fixture");
}

#[gpui::test]
fn html_file_preview_renders_injected_attribute_syntax_from_real_document(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(76);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_html_preview_attribute_injections",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_attribute_injections.html");
    let preview_abs_path = workdir.join(&file_rel);
    let onclick_line = r#"<button onclick="const value = 1;">go</button>"#;
    let style_line = r#"<div style="color: red; display: block">ok</div>"#;
    let onclick_line_ix = 0usize;
    let style_line_ix = 1usize;
    let lines: Arc<Vec<String>> = Arc::new(vec![onclick_line.to_string(), style_line.to_string()]);
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create HTML attribute preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write HTML attribute preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, preview_text.len(), cx);
            });
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "HTML preview attribute injection syntax render",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Html)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(onclick_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == onclick_line
                            && highlights_include_range(styled.highlights.as_ref(), 17..22)
                            && highlights_include_range(styled.highlights.as_ref(), 31..32)
                    })
                && pane
                    .worktree_preview_segments_cache_get(style_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == style_line
                            && highlights_include_range(styled.highlights.as_ref(), 12..17)
                            && highlights_include_range(styled.highlights.as_ref(), 24..31)
                    })
        },
        |pane| {
            let onclick_cached = pane
                .worktree_preview_segments_cache_get(onclick_line_ix)
                .map(styled_debug_info);
            let style_cached = pane
                .worktree_preview_segments_cache_get(style_line_ix)
                .map(styled_debug_info);
            format!(
                "active={} preview_path={:?} language={:?} prepared={:?} onclick_cached={onclick_cached:?} style_cached={style_cached:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup HTML attribute preview fixture");
}

#[gpui::test]
fn added_file_preview_text_file_materializes_and_uses_prepared_syntax_highlighting(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(77);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_added_preview_prepared_syntax",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("added_preview.html");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_source_path = workdir.join(".added_preview_source.html");
    let script_line = "const previewValue = 7;";
    let style_line = "color: red;";
    let script_line_ix = 1usize;
    let style_line_ix = 4usize;
    let preview_text = [
        "<script>",
        script_line,
        "</script>",
        "<style>",
        style_line,
        "</style>",
    ]
    .join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create added preview prepared syntax workdir");
    std::fs::write(&preview_source_path, &preview_text)
        .expect("write added preview prepared syntax fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            repo.diff_state.diff_file = gitcomet_state::model::Loadable::Error(
                "materialized diff_file should not be consulted for added preview prepared syntax"
                    .into(),
            );
            repo.diff_state.diff_preview_text_file = gitcomet_state::model::Loadable::Ready(Some(
                Arc::new(gitcomet_core::domain::DiffPreviewTextFile::new(
                    preview_source_path.clone(),
                    gitcomet_core::domain::DiffPreviewTextSide::New,
                )),
            ));
            repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);

            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "added preview text-file prepared syntax render",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_source_path.as_ref() == Some(&preview_source_path)
                && pane.worktree_preview_text.as_ref() == preview_text
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Html)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(script_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == script_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                            && highlights_include_range(styled.highlights.as_ref(), 21..22)
                    })
                && pane
                    .worktree_preview_segments_cache_get(style_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == style_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                    })
        },
        |pane| {
            let script_cached = pane
                .worktree_preview_segments_cache_get(script_line_ix)
                .map(styled_debug_info);
            let style_cached = pane
                .worktree_preview_segments_cache_get(style_line_ix)
                .map(styled_debug_info);
            format!(
                "active={} preview_path={:?} source_path={:?} text_len={} language={:?} prepared={:?} script_cached={script_cached:?} style_cached={style_cached:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_source_path.clone(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup added preview prepared syntax fixture");
}

#[gpui::test]
fn deleted_file_preview_text_file_materializes_and_uses_prepared_syntax_highlighting(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(78);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_deleted_preview_prepared_syntax",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("deleted_preview.html");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_source_path = workdir.join(".deleted_preview_source.html");
    let script_line = "const removedValue = 9;";
    let style_line = "color: blue;";
    let script_line_ix = 1usize;
    let style_line_ix = 4usize;
    let preview_text = [
        "<script>",
        script_line,
        "</script>",
        "<style>",
        style_line,
        "</style>",
    ]
    .join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create deleted preview prepared syntax workdir");
    std::fs::write(&preview_source_path, &preview_text)
        .expect("write deleted preview prepared syntax fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Deleted,
                gitcomet_core::domain::DiffArea::Staged,
            );
            repo.diff_state.diff_file = gitcomet_state::model::Loadable::Error(
                "materialized diff_file should not be consulted for deleted preview prepared syntax"
                    .into(),
            );
            repo.diff_state.diff_preview_text_file = gitcomet_state::model::Loadable::Ready(Some(
                Arc::new(gitcomet_core::domain::DiffPreviewTextFile::new(
                    preview_source_path.clone(),
                    gitcomet_core::domain::DiffPreviewTextSide::Old,
                )),
            ));
            repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);

            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "deleted preview text-file prepared syntax render",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_source_path.as_ref() == Some(&preview_source_path)
                && pane.worktree_preview_text.as_ref() == preview_text
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Html)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(script_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == script_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                            && highlights_include_range(styled.highlights.as_ref(), 21..22)
                    })
                && pane
                    .worktree_preview_segments_cache_get(style_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == style_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..5)
                    })
        },
        |pane| {
            let script_cached = pane
                .worktree_preview_segments_cache_get(script_line_ix)
                .map(styled_debug_info);
            let style_cached = pane
                .worktree_preview_segments_cache_get(style_line_ix)
                .map(styled_debug_info);
            format!(
                "active={} preview_path={:?} source_path={:?} text_len={} language={:?} prepared={:?} script_cached={script_cached:?} style_cached={style_cached:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_source_path.clone(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup deleted preview prepared syntax fixture");
}

/// Clicking a delimiter in the read-only file preview lights it and its partner.
///
/// Asserts the projected line/offset spans rather than painted pixels:
/// `#[gpui::test]` runs a `NoopTextSystem` where every glyph measures the same,
/// so an x coordinate proves nothing about which character was hit.
#[gpui::test]
fn file_preview_click_lights_the_matching_json_braces(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(918);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_pair_json",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_pair.json");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "{".to_string(),
        r#"  "items": [1, 2],"#.to_string(),
        r#"  "name": "x""#.to_string(),
        "}".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview pair workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write preview pair fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    // The pair comes off the retained tree, so the parse has to have landed --
    // under a tight foreground budget it defers to the background build and the
    // click would otherwise resolve to no pair, intermittently.
    wait_for_main_pane_condition(
        cx,
        &view,
        "JSON preview prepared syntax",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            (
                pane.is_file_preview_active(),
                pane.worktree_preview_prepared_syntax_document().is_some(),
            )
        },
    );

    // Line 1 is `  "items": [1, 2],`: the brackets sit at columns 11 and 16.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        1,
        DiffTextRegion::Inline,
        11..12,
        "preview pair bracket hitbox",
    );
    simulate_counted_click(cx, click, 1);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let pair = pane
            .diff_text_pair_match_for_tests()
            .expect("clicking `[` should light its pair");
        assert_eq!(pair.kind, rows::SyntaxPairKind::Bracket);
        assert_eq!(
            pair.spans
                .iter()
                .map(|span| (span.source_visible_ix, span.range.clone()))
                .collect::<Vec<_>>(),
            vec![(1, 11..12), (1, 16..17)]
        );

        // And the row query hands the paint path exactly those two ranges.
        let ranges = pane.diff_text_local_pair_ranges(1, DiffTextRegion::Inline);
        assert_eq!(ranges.as_slice(), &[11..12, 16..17]);
        assert!(
            pane.diff_text_local_pair_ranges(0, DiffTextRegion::Inline)
                .is_empty(),
            "a row holding neither end paints nothing"
        );
    });

    // Line 3 is just `}`. Its right half resolves to caret boundary 1, exactly
    // the offset that trailing blank space clamps to, but it is still visibly a
    // click on the delimiter and must light the outer braces.
    let final_glyph_click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        3,
        DiffTextRegion::Inline,
        1..2,
        "right half of final preview delimiter",
    );
    simulate_counted_click(cx, final_glyph_click, 1);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let pair = pane
            .diff_text_pair_match_for_tests()
            .expect("the right half of the final `}` should light its pair");
        assert_eq!(
            pair.spans
                .iter()
                .map(|span| (span.source_visible_ix, span.range.clone()))
                .collect::<Vec<_>>(),
            vec![(0, 0..1), (3, 0..1)]
        );
    });

    // A real click in the blank portion of that same row resolves to the same
    // caret boundary, but its pixel position is beyond the painted glyph and
    // therefore must clear, rather than recreate, the highlight.
    let trailing_blank_click = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let hitbox = pane
            .diff_text_hitboxes
            .get(&(3, DiffTextRegion::Inline))
            .expect("closing-brace row hitbox");
        let position = point(
            (hitbox.bounds.right() - px(1.0)).max(hitbox.bounds.left()),
            hitbox.bounds.center().y,
        );
        assert_eq!(
            pane.diff_text_offset_for_position(3, DiffTextRegion::Inline, position),
            Some(1),
            "blank space and the glyph's right half intentionally share a caret boundary"
        );
        position
    });
    simulate_counted_click(cx, trailing_blank_click, 1);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.diff_text_pair_match_for_tests().is_none());
        assert!(pane.diff_text_occurrences_for_tests().is_empty());
    });

    // A double-click selects a word, and a selection is the user working on a
    // span rather than sitting in one -- the pair must not stay lit under it.
    simulate_counted_click(cx, click, 2);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.diff_text_has_selection(),
            "double click should select the token"
        );
        assert!(
            pane.diff_text_pair_match_for_tests().is_none(),
            "a double click selects a span, so the pair highlight must be dismissed"
        );
    });

    simulate_counted_click(cx, click, 1);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                assert!(
                    pane.diff_text_pair_match_for_tests().is_some(),
                    "the single click should restore the pair before the refresh"
                );
                pane.diff_text_occurrences
                    .entry((1, DiffTextRegion::Inline))
                    .or_default()
                    .push(3..8);
            });
        });
    });

    let refreshed_lines: Arc<Vec<String>> = Arc::new(vec![
        "{".to_string(),
        r#"  "items": (1, 2),"#.to_string(),
        r#"  "name": "updated""#.to_string(),
        "}".to_string(),
    ]);
    let refreshed_len = refreshed_lines.join("\n").len();
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let refreshed_lines = Arc::clone(&refreshed_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    refreshed_lines,
                    refreshed_len,
                    cx,
                );
            });
        });
    });
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.diff_text_pair_match_for_tests().is_none(),
            "a preview source refresh must discard pair spans from the old rows"
        );
        assert!(
            pane.diff_text_occurrences_for_tests().is_empty(),
            "a preview source refresh must discard occurrences from the old rows"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup preview pair fixture");
}

/// The same path, across lines and with whole tags rather than single chars.
#[gpui::test]
fn file_preview_click_lights_whole_html_tags_across_lines(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(919);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_pair_html",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_pair.html");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        r#"<div class="card">"#.to_string(),
        "  <span>hi</span>".to_string(),
        "</div>".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview html workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write preview html fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "HTML preview prepared syntax",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            (
                pane.is_file_preview_active(),
                pane.worktree_preview_prepared_syntax_document().is_some(),
            )
        },
    );

    // Click the element name in the outer start tag on line 0.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        0,
        DiffTextRegion::Inline,
        1..4,
        "preview pair tag hitbox",
    );
    simulate_counted_click(cx, click, 1);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let pair = pane
            .diff_text_pair_match_for_tests()
            .expect("clicking inside `<div ...>` should light the element");
        assert_eq!(pair.kind, rows::SyntaxPairKind::Tag);
        assert_eq!(
            pair.spans
                .iter()
                .map(|span| (span.source_visible_ix, span.range.clone()))
                .collect::<Vec<_>>(),
            vec![(0, 0..18), (2, 0..6)],
            "the whole start tag, attributes included"
        );

        // Each end paints on its own row and nowhere else.
        assert_eq!(
            pane.diff_text_local_pair_ranges(0, DiffTextRegion::Inline)
                .into_vec(),
            vec![0..18]
        );
        assert_eq!(
            pane.diff_text_local_pair_ranges(2, DiffTextRegion::Inline)
                .into_vec(),
            vec![0..6]
        );
        assert!(
            pane.diff_text_local_pair_ranges(1, DiffTextRegion::Inline)
                .is_empty()
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup preview html fixture");
}

/// Clicking a name lights every other use of it, and the enclosing construct
/// stays lit too -- one click answers both "what is this" and "where else".
#[gpui::test]
fn file_preview_click_lights_every_use_of_the_clicked_name(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(941);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_occurrences",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("occurrences.rs");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "fn main() {".to_string(),
        "    let values = 1;".to_string(),
        "    // values in a comment".to_string(),
        "    let sum = values + 1;".to_string(),
        "}".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create occurrences workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write occurrences fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "occurrences preview prepared syntax",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            (
                pane.is_file_preview_active(),
                pane.worktree_preview_prepared_syntax_document().is_some(),
            )
        },
    );

    // Line 1 is `    let values = 1;`: the name starts at column 8.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        1,
        DiffTextRegion::Inline,
        8..14,
        "occurrence click target",
    );
    simulate_counted_click(cx, click, 1);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_text_occurrences_for_tests(),
            vec![(1, 8..14), (3, 14..20)],
            "the declaration and the later use, never the one in the comment"
        );
        assert_eq!(
            pane.diff_text_local_occurrence_ranges(3, DiffTextRegion::Inline)
                .into_vec(),
            vec![14..20]
        );
        assert!(
            pane.diff_text_local_occurrence_ranges(2, DiffTextRegion::Inline)
                .is_empty(),
            "the comment row must stay unwashed"
        );
        // And the enclosing construct is lit by the same click.
        assert!(
            pane.diff_text_pair_match_for_tests().is_some(),
            "clicking inside the function body should also light its braces"
        );
    });

    // Both reach the paint pass, not just the state.
    cx.update(|_window, _app| rows::clear_diff_paint_log_for_tests());
    draw_and_drain_test_window(cx);
    let painted = rows::diff_paint_log_for_tests()
        .into_iter()
        .find(|record| record.visible_ix == 3 && record.region == DiffTextRegion::Inline)
        .expect("row 3 should have painted");
    assert_eq!(painted.occurrence_quads, vec![14..20]);

    std::fs::remove_dir_all(&workdir).expect("cleanup occurrences fixture");
}

#[gpui::test]
fn untracked_json_file_preview_keeps_underscored_string_value_highlighted(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(177);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_json_preview_string_value",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_policy.json");
    let preview_abs_path = workdir.join(&file_rel);
    let target_line_ix = 3usize;
    let target_line = r#"  "transition_policy": "adjacent_and_first","#;
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "{".to_string(),
        r#"  "schema_version": 1,"#.to_string(),
        r#"  "group": "nv_purchases_tab_strip","#.to_string(),
        target_line.to_string(),
        r#"  "match_strategy": "backend_node_id","#.to_string(),
        r#"  "row_selection": "fixture_clickable_flag","#.to_string(),
        r#"  "assertions": ["#.to_string(),
        r#"    "common_backend_segment_ids""#.to_string(),
        "  ],".to_string(),
        r#"  "fixtures": ["#.to_string(),
        "    {".to_string(),
        r#"      "order": 1,"#.to_string(),
        r#"      "name": "nv_purchases_tab_strip_test","#.to_string(),
        r#"      "file": "001_nv_purchases_tab_strip_test.json""#.to_string(),
        "    }".to_string(),
        "  ]".to_string(),
        "}".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");
    let value_start = target_line
        .find(r#""adjacent_and_first""#)
        .expect("fixture should contain JSON string value");
    let value_end = value_start + r#""adjacent_and_first""#.len();

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create JSON preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write JSON preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });

    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "JSON preview string value syntax render",
        |pane| {
            let string_color = pane.theme.syntax.string.into_color();
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Json)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(target_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == target_line
                            && (value_start..value_end).all(|ix| {
                                styled.highlights.iter().any(|(range, style)| {
                                    range.contains(&ix) && style.color == Some(string_color)
                                })
                            })
                            && !styled.highlights.iter().any(|(range, style)| {
                                range.start < value_end
                                    && value_start < range.end
                                    && style.color.is_some()
                                    && style.color != Some(string_color)
                            })
                    })
        },
        |pane| {
            let row_cache = pane
                .worktree_preview_segments_cache_get(target_line_ix)
                .map(styled_debug_info_with_styles);
            format!(
                "active={} preview_path={:?} language={:?} prepared={:?} row_cache={row_cache:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup JSON preview fixture");
}

#[gpui::test]
fn large_file_preview_keeps_prepared_syntax_document_above_old_line_gate(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(52);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_large_file_preview_syntax",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("large_preview.rs");
    let line_count = 4_001usize;
    let lines: Arc<Vec<String>> = Arc::new(
        (0..line_count)
            .map(|ix| format!("let preview_value_{ix}: usize = {ix};"))
            .collect(),
    );
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create large preview workdir");
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write large preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let workdir = workdir.clone();
            let file_rel = file_rel.clone();
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    workdir.join(&file_rel),
                    lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "large file preview prepared syntax document",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_line_count() == Some(line_count)
                && pane.worktree_preview_text.len() == preview_text.len()
                && pane.worktree_preview_line_starts.len() == line_count
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Rust)
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            format!(
                "active_repo={:?} diff_target={:?} preview_path={:?} line_count={:?} text_len={} line_starts={} syntax_language={:?} prepared_document={:?}",
                pane.active_repo().map(|repo| repo.id),
                pane.active_repo()
                    .and_then(|repo| repo.diff_state.diff_target.clone()),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_line_count(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_line_starts.len(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup large preview fixture");
}

/// Main-pane frame cost with a large file preview open, as each scroll step
/// pays it (the pane's own notify, other panes cached), with and without a
/// search query. Ignored: a measurement, not a check.
#[gpui::test]
#[ignore = "timing probe"]
fn timing_large_file_preview_frame(cx: &mut gpui::TestAppContext) {
    use std::time::Instant;

    let _cached_views = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(53);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_timing_large_file_preview",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("large_preview.rs");
    let line_count = 30_000usize;
    let lines: Arc<Vec<String>> = Arc::new(
        (0..line_count)
            .map(|ix| format!("let preview_value_{ix}: usize = compute({ix}, &state);"))
            .collect(),
    );
    let preview_text = lines.join("\n");
    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview workdir");
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write preview fixture");
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let path = workdir.join(&file_rel);
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, path, lines, preview_text.len(), cx);
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "large file preview prepared syntax document",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_text.len() == preview_text.len()
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| pane.worktree_preview_text.len(),
    );
    for query in ["", "preview_value_1"] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.diff_renderer.update(cx, |pane, cx| {
                    pane.diff_search_query = query.into();
                    cx.notify();
                });
            });
        });
        let notify_and_draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, app| {
                let diff_renderer = view.read(app).diff_renderer.clone();
                diff_renderer.update(app, |_pane, cx| cx.notify());
                let _ = window.draw(app);
            });
        };
        for _ in 0..5 {
            notify_and_draw(cx);
        }
        const FRAMES: usize = 60;
        let mut frame_ms = Vec::with_capacity(FRAMES);
        for _ in 0..FRAMES {
            let started = Instant::now();
            notify_and_draw(cx);
            frame_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        frame_ms.sort_by(f64::total_cmp);
        println!(
            "timing large_file_preview_frame bytes={} query={:?} p50={:.3}ms p90={:.3}ms",
            preview_text.len(),
            query,
            frame_ms[FRAMES / 2],
            frame_ms[FRAMES * 9 / 10],
        );
    }
    let _ = std::fs::remove_dir_all(&workdir);
}

#[gpui::test]
fn oversized_json_preview_uses_visible_line_fallback_without_prepared_syntax_document(
    cx: &mut gpui::TestAppContext,
) {
    const OBJECT_COUNT: usize = 512;
    const PAYLOAD_BYTES: usize = 16 * 1024;
    const PREPARED_DOCUMENT_MAX_BYTES: usize = 8 * 1024 * 1024;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(81);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_oversized_json_preview_syntax",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("oversized_preview.json");
    let preview_abs_path = workdir.join(&file_rel);
    let lines_vec = build_large_json_array_lines(OBJECT_COUNT, PAYLOAD_BYTES);
    let target_line_ix = 1usize;
    let target_line = lines_vec[target_line_ix].clone();
    let line_count = lines_vec.len();
    let preview_text = lines_vec.join("\n");
    let lines: Arc<Vec<String>> = Arc::new(lines_vec);

    assert!(
        line_count < 4_001,
        "fixture should stay below the old line-count gate so this test specifically exercises the new byte gate"
    );
    assert!(
        preview_text.len() > PREPARED_DOCUMENT_MAX_BYTES,
        "fixture should exceed the prepared-document byte gate"
    );

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create oversized JSON preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write oversized JSON preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, preview_text.len(), cx);
            });
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "oversized JSON preview heuristic syntax fallback",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_line_count() == Some(line_count)
                && pane.worktree_preview_text.len() == preview_text.len()
                && pane.worktree_preview_text.len() > PREPARED_DOCUMENT_MAX_BYTES
                && pane.worktree_preview_line_starts.len() == line_count
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Json)
                && pane.worktree_preview_prepared_syntax_document().is_none()
                && pane
                    .worktree_preview_segments_cache_get(target_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == target_line && !styled.highlights.is_empty()
                    })
        },
        |pane| {
            let row_cache = pane
                .worktree_preview_segments_cache_get(target_line_ix)
                .map(styled_debug_info_with_styles);
            format!(
                "preview_path={:?} line_count={:?} text_len={} language={:?} prepared_document={:?} row_cache={row_cache:?}",
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_line_count(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let styled = pane
            .worktree_preview_segments_cache_get(target_line_ix)
            .expect("oversized JSON preview should cache the visible fallback row");
        assert!(
            pane.worktree_preview_prepared_syntax_document().is_none(),
            "oversized JSON preview should stay on the visible-line fallback path"
        );
        assert!(
            !styled.highlights.is_empty(),
            "oversized JSON preview should still render heuristic syntax highlights for visible rows"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup oversized JSON preview fixture");
}

#[gpui::test]
fn minified_json_preview_streams_visible_slice_for_giant_line(cx: &mut gpui::TestAppContext) {
    const PREPARED_DOCUMENT_MAX_BYTES: usize = 8 * 1024 * 1024;
    const PAYLOAD_BYTES: usize = PREPARED_DOCUMENT_MAX_BYTES + 256 * 1024;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(91);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_minified_json_preview_streamed",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("streamed_preview.json");
    let preview_abs_path = workdir.join(&file_rel);
    let long_json = format!(
        r#"{{"title":"Ä","needle":"preview-streamed","payload":"{}","tail":true}}"#,
        "x".repeat(PAYLOAD_BYTES)
    );
    let lines: Arc<Vec<String>> = Arc::new(vec![long_json.clone()]);

    assert!(
        long_json.len() > PREPARED_DOCUMENT_MAX_BYTES,
        "fixture should exceed the prepared-document byte gate"
    );

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create streamed preview workdir");
    std::fs::write(&preview_abs_path, &long_json).expect("write streamed preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, long_json.len(), cx);
            });
        });
    });

    cx.update(|window, app| {
        rows::clear_diff_paint_log_for_tests();
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "streamed minified preview horizontal overflow",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_text.len() == long_json.len()
                && pane.worktree_preview_text.len() > PREPARED_DOCUMENT_MAX_BYTES
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Json)
                && pane.worktree_preview_prepared_syntax_document().is_none()
                && pane
                    .worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x
                    > px(0.0)
        },
        |pane| {
            format!(
                "preview_path={:?} text_len={} language={:?} prepared_document={:?} max_offset={:?}",
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
                pane.worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
            )
        },
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let hitbox = pane
            .diff_text_hitboxes
            .get(&(0, DiffTextRegion::Inline))
            .expect("streamed preview row should install a diff hitbox");
        assert!(
            hitbox.streamed_ascii_monospace_cell_width.is_some(),
            "giant preview row should use streamed monospace hit-testing"
        );
        assert!(
            pane.worktree_preview_segments_cache_get(0).is_none(),
            "streamed preview rows should bypass the full-line styled row cache"
        );
        assert!(
            pane.worktree_preview_prepared_syntax_document().is_none(),
            "oversized minified preview should stay on the streamed heuristic fallback path"
        );

        let paint_record = rows::diff_paint_log_for_tests()
            .into_iter()
            .find(|record| record.visible_ix == 0 && record.region == DiffTextRegion::Inline)
            .expect("streamed preview draw should record the visible line paint");
        assert!(
            paint_record.text.len() < long_json.len(),
            "streamed preview should paint only a visible slice, got {} of {} bytes",
            paint_record.text.len(),
            long_json.len()
        );
        assert!(
            !paint_record.text.is_empty(),
            "streamed preview should still paint a non-empty visible slice"
        );
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                let handle = pane.worktree_preview_scroll.0.borrow().base_handle.clone();
                let max_offset = handle.max_offset();
                handle.set_offset(point(-max_offset.x.min(px(2400.0)), px(0.0)));
                cx.notify();
            });
        });
    });

    cx.update(|window, app| {
        rows::clear_diff_paint_log_for_tests();
        window.refresh();
        let _ = window.draw(app);
    });

    cx.update(|_window, _app| {
        let paint_record = rows::diff_paint_log_for_tests()
            .into_iter()
            .find(|record| record.visible_ix == 0 && record.region == DiffTextRegion::Inline)
            .expect(
                "horizontally scrolled streamed preview draw should record the visible line paint",
            );
        assert!(
            paint_record.text.as_ref().starts_with('x'),
            "scrolled preview slice should start inside the payload string, got {:?}",
            &paint_record.text.as_ref()[..paint_record.text.len().min(32)]
        );
        assert!(
            paint_record
                .highlights
                .iter()
                .any(|(range, color, background)| {
                    range.start == 0 && range.end > 32 && color.is_some() && background.is_none()
                }),
            "scrolled preview slice should keep string highlighting from the payload context: {:?}",
            paint_record.highlights
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup streamed preview fixture");
}

#[gpui::test]
fn a_one_sided_commit_diff_keeps_its_commit_badge(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{DiffPreviewTextSide, FileStatusKind};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(194);
    let workdir = tempfile::tempdir().expect("workdir");
    let source = workdir.path().join("blob.txt");
    std::fs::write(&source, "one\ntwo\n").expect("write the one-sided blob");
    let commit_id = gitcomet_core::domain::CommitId("deadbeef".into());
    for (revision, (kind, side, content_preview)) in [
        (FileStatusKind::Deleted, DiffPreviewTextSide::Old, false),
        (FileStatusKind::Added, DiffPreviewTextSide::New, false),
        (FileStatusKind::Added, DiffPreviewTextSide::New, true),
    ]
    .into_iter()
    .enumerate()
    {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, workdir.path());
                repo.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::commit(
                    commit_id.clone(),
                    "notes.txt".into(),
                ));
                repo.diff_state.diff_state_rev = revision as u64 + 1;
                repo.diff_state.content_preview = content_preview;
                repo.diff_state.diff_preview_text_file =
                    gitcomet_state::model::Loadable::Ready(Some(Arc::new(
                        gitcomet_core::domain::DiffPreviewTextFile::new(source.clone(), side),
                    )));
                repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(
                    Arc::new(gitcomet_core::domain::CommitDetails {
                        id: commit_id.clone(),
                        message: "change notes".to_string(),
                        author_name: String::new(),
                        author_email: String::new(),
                        authored_at_unix: 0,
                        committed_at: "2026-04-07T12:00:00Z".to_string(),
                        committed_at_unix: 0,
                        parent_ids: vec![],
                        files: vec![gitcomet_core::domain::CommitFileChange::new(
                            "notes.txt".into(),
                            kind,
                        )],
                    }),
                );
                repo.history_state.commit_details_rev = revision as u64 + 1;
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
        wait_for_main_pane_condition(
            cx,
            &view,
            "the commit file drawn whole",
            |pane| pane.is_file_preview_active(),
            |pane| format!("preview={:?}", pane.worktree_preview),
        );
        draw_and_drain_test_window(cx);
        assert_eq!(
            cx.debug_bounds("diff_unselected_commit_badge").is_some(),
            !content_preview,
            "{kind:?}, opened as content: {content_preview}"
        );
    }
}

#[gpui::test]
fn committed_deleted_minified_utf8_json_preview_streams_from_indexed_source(
    cx: &mut gpui::TestAppContext,
) {
    let tab_width = 4;

    const PREPARED_DOCUMENT_MAX_BYTES: usize = 8 * 1024 * 1024;
    const PAYLOAD_BYTES: usize = PREPARED_DOCUMENT_MAX_BYTES + 256 * 1024;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(193);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_committed_deleted_streamed_preview",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("report.json");
    let preview_source_path = workdir.join(".committed_deleted_preview_source.json");
    let commit_id = gitcomet_core::domain::CommitId("deadbeef".into());
    let long_json = format!(
        r#"{{"title":"Ä","needle":"preview-streamed","payload":"{}","tail":true}}"#,
        "x".repeat(PAYLOAD_BYTES)
    );
    assert!(
        long_json.len() > PREPARED_DOCUMENT_MAX_BYTES,
        "fixture should exceed the prepared-document byte gate"
    );

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create committed deleted preview workdir");
    std::fs::write(&preview_source_path, &long_json)
        .expect("write committed deleted preview source");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            repo.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::commit(
                commit_id.clone(),
                file_rel.clone(),
            ));
            repo.diff_state.diff_state_rev = 1;
            repo.diff_state.diff = gitcomet_state::model::Loadable::Error(
                "parsed patch diff should not be consulted for committed deleted preview".into(),
            );
            repo.diff_state.diff_file = gitcomet_state::model::Loadable::Error(
                "materialized diff_file should not be consulted for committed deleted preview"
                    .into(),
            );
            repo.diff_state.diff_preview_text_file = gitcomet_state::model::Loadable::Ready(Some(
                Arc::new(gitcomet_core::domain::DiffPreviewTextFile::new(
                    preview_source_path.clone(),
                    gitcomet_core::domain::DiffPreviewTextSide::Old,
                )),
            ));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: commit_id.clone(),
                    message: "remove report".to_string(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-04-07T12:00:00Z".to_string(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![gitcomet_core::domain::CommitFileChange::new(
                        file_rel.clone(),
                        gitcomet_core::domain::FileStatusKind::Deleted,
                    )],
                },
            ));
            repo.history_state.commit_details_rev = 1;

            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "committed deleted streamed preview indexed source",
        |pane| {
            pane.worktree_preview_path.as_ref() == Some(&workdir.join(&file_rel))
                && pane.worktree_preview_source_path.as_ref() == Some(&preview_source_path)
                && matches!(
                    pane.worktree_preview,
                    gitcomet_state::model::Loadable::Ready(1)
                )
                && pane.worktree_preview_text.is_empty()
        },
        |pane| {
            format!(
                "preview={:?} preview_path={:?} source_path={:?} text_len={} line_count={:?}",
                pane.worktree_preview,
                pane.worktree_preview_path,
                pane.worktree_preview_source_path,
                pane.worktree_preview_text.len(),
                pane.worktree_preview_line_count(),
            )
        },
    );

    cx.update(|window, app| {
        rows::clear_diff_paint_log_for_tests();
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "committed deleted streamed preview horizontal overflow",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.worktree_preview_path.as_ref() == Some(&workdir.join(&file_rel))
                && pane.worktree_preview_source_path.as_ref() == Some(&preview_source_path)
                && pane.worktree_preview_text.is_empty()
                && pane.worktree_preview_prepared_syntax_document().is_none()
                && pane
                    .worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
                    .x
                    > px(0.0)
        },
        |pane| {
            format!(
                "preview_path={:?} source_path={:?} prepared_document={:?} max_offset={:?}",
                pane.worktree_preview_path,
                pane.worktree_preview_source_path,
                pane.worktree_preview_prepared_syntax_document(),
                pane.worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .max_offset()
            )
        },
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.worktree_preview_text.is_empty(),
            "committed deleted preview should stay file-backed"
        );
        assert!(
            pane.worktree_preview_prepared_syntax_document().is_none(),
            "committed deleted preview should stay on the streamed heuristic path"
        );
        let hitbox = pane
            .diff_text_hitboxes
            .get(&(0, DiffTextRegion::Inline))
            .expect("streamed preview row should install a diff hitbox");
        assert!(
            hitbox.streamed_ascii_monospace_cell_width.is_some(),
            "giant UTF-8 preview row should still use streamed hit-testing"
        );
        assert!(
            pane.worktree_preview_segments_cache_get(0).is_none(),
            "streamed indexed preview rows should bypass the full-line styled row cache"
        );
        let ((source_visible_ix, visual_range), visual_range_metrics) =
            crate::perf_alloc::measure_allocations(|| {
                pane.diff_text_visual_source_range_for_region(0, DiffTextRegion::Inline)
            });
        assert_eq!(source_visible_ix, 0);
        assert_eq!(visual_range, 0..long_json.len());

        let raw_text = pane
            .worktree_preview_line_raw_text(0)
            .expect("streamed preview line should be addressable");
        let (_, materialized_metrics) = crate::perf_alloc::measure_allocations(|| {
            let full_text = crate::view::file_diff_display_text(tab_width, &raw_text);
            std::hint::black_box(full_text.len());
        });
        assert!(
            visual_range_metrics.alloc_bytes.saturating_mul(16) < materialized_metrics.alloc_bytes,
            "no-wrap visual source range should not materialize the full preview row: range={visual_range_metrics:?} materialized={materialized_metrics:?}"
        );

        let paint_record = rows::diff_paint_log_for_tests()
            .into_iter()
            .find(|record| record.visible_ix == 0 && record.region == DiffTextRegion::Inline)
            .expect("committed deleted streamed preview should record the visible line paint");
        assert!(
            paint_record.text.len() < long_json.len(),
            "committed deleted streamed preview should paint only a visible slice, got {} of {} bytes",
            paint_record.text.len(),
            long_json.len()
        );
        assert!(
            !paint_record.text.is_empty(),
            "committed deleted streamed preview should still paint a non-empty visible slice"
        );
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                let handle = pane.worktree_preview_scroll.0.borrow().base_handle.clone();
                let max_offset = handle.max_offset();
                handle.set_offset(point(-max_offset.x.min(px(2400.0)), px(0.0)));
                cx.notify();
            });
        });
    });

    cx.update(|window, app| {
        rows::clear_diff_paint_log_for_tests();
        window.refresh();
        let _ = window.draw(app);
    });

    cx.update(|_window, _app| {
        let paint_record = rows::diff_paint_log_for_tests()
            .into_iter()
            .find(|record| record.visible_ix == 0 && record.region == DiffTextRegion::Inline)
            .expect(
                "horizontally scrolled committed deleted streamed preview should record the visible line paint",
            );
        assert!(
            paint_record.text.as_ref().starts_with('x'),
            "scrolled committed deleted preview slice should start inside the payload string, got {:?}",
            &paint_record.text.as_ref()[..paint_record.text.len().min(32)]
        );
        assert!(
            paint_record
                .highlights
                .iter()
                .any(|(range, color, background)| {
                    range.start == 0 && range.end > 32 && color.is_some() && background.is_none()
                }),
            "scrolled committed deleted preview slice should keep payload string highlighting: {:?}",
            paint_record.highlights
        );
    });

    // Painting reads the visible slice; a redraw must not load the whole row.
    let _ = gitcomet_core::file_diff::take_file_slice_bytes_read_for_tests();
    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });
    let read = gitcomet_core::file_diff::take_file_slice_bytes_read_for_tests();
    assert!(
        read < 64 * 1024,
        "a redraw read {read} bytes of the {} byte preview row",
        long_json.len()
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup committed deleted preview fixture");
}

#[gpui::test]
fn minified_json_preview_partial_copy_uses_streamed_line_slice(cx: &mut gpui::TestAppContext) {
    const PAYLOAD_BYTES: usize = 256 * 1024;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(191);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_minified_json_preview_partial_copy",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("streamed_preview_copy.json");
    let preview_abs_path = workdir.join(&file_rel);
    let needle = "preview-streamed-copy";
    let long_json = format!(
        r#"{{"needle":"{needle}","payload":"{}","tail":true}}"#,
        "x".repeat(PAYLOAD_BYTES)
    );
    let lines: Arc<Vec<String>> = Arc::new(vec![long_json.clone()]);
    let start = long_json
        .find(needle)
        .expect("streamed preview copy needle should exist");
    let end = start + needle.len();

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create streamed preview copy workdir");
    std::fs::write(&preview_abs_path, &long_json).expect("write streamed preview copy fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, long_json.len(), cx);
            });
        });
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.diff_text_anchor = Some(DiffTextPos {
                    source_visible_ix: 0,
                    region: DiffTextRegion::Inline,
                    offset: start,
                });
                pane.diff_text_head = Some(DiffTextPos {
                    source_visible_ix: 0,
                    region: DiffTextRegion::Inline,
                    offset: end,
                });
                pane.diff_text_selection_owner.adopt(window, cx);
                pane.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx);
            });
        });
    });

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(needle.to_string())
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.worktree_preview_segments_cache_get(0).is_none(),
            "streamed preview partial copy should not populate the styled row cache"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup streamed preview copy fixture");
}

#[gpui::test]
fn minified_json_preview_context_menu_copy_uses_streamed_line_target(
    cx: &mut gpui::TestAppContext,
) {
    const PAYLOAD_BYTES: usize = 96 * 1024;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(192);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_minified_json_preview_context_menu_copy",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("streamed_preview_context_menu.json");
    let preview_abs_path = workdir.join(&file_rel);
    let long_json = format!(
        r#"{{"needle":"preview-streamed-context-menu","payload":"{}","tail":true}}"#,
        "x".repeat(PAYLOAD_BYTES)
    );

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create streamed preview context-menu workdir");
    std::fs::write(&preview_abs_path, &long_json)
        .expect("write streamed preview context-menu fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            repo.diff_state.diff_file = gitcomet_state::model::Loadable::Error(
                "materialized diff_file should not be consulted for streamed preview context menu"
                    .into(),
            );
            repo.diff_state.diff_preview_text_file = gitcomet_state::model::Loadable::Ready(Some(
                Arc::new(gitcomet_core::domain::DiffPreviewTextFile::new(
                    preview_abs_path.clone(),
                    gitcomet_core::domain::DiffPreviewTextSide::New,
                )),
            ));
            repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);
            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "streamed materialized preview ready before opening preview context menu",
        |pane| {
            pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_source_path.as_ref() == Some(&preview_abs_path)
                && matches!(
                    pane.worktree_preview,
                    gitcomet_state::model::Loadable::Ready(1)
                )
                && pane.worktree_preview_text.as_ref() == long_json
        },
        |pane| {
            format!(
                "preview={:?} preview_path={:?} source_path={:?} text_len={} line_count={:?}",
                pane.worktree_preview,
                pane.worktree_preview_path,
                pane.worktree_preview_source_path,
                pane.worktree_preview_text.len(),
                pane.worktree_preview_line_count(),
            )
        },
    );

    cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.open_diff_editor_context_menu(
                0,
                DiffTextRegion::Inline,
                gpui::point(px(24.0), px(24.0)),
                window,
                cx,
            );
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, _cx| {
                let Some(popover_kind) = host.popover_kind_for_tests() else {
                    panic!("expected streamed preview context menu popover");
                };

                match popover_kind {
                    PopoverKind::DiffEditorMenu {
                        copy_text,
                        copy_target,
                        ..
                    } => {
                        assert_eq!(copy_text, None);
                        assert_eq!(copy_target, Some((0, DiffTextRegion::Inline)));
                    }
                    _ => panic!("expected streamed preview diff editor menu"),
                }
            });
        });
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let popover_kind = host
                    .popover_kind_for_tests()
                    .expect("expected streamed preview context menu popover kind");
                let model = host
                    .context_menu_model(&popover_kind, cx)
                    .expect("expected streamed preview context menu model");
                let copy_action = model.items.iter().find_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Copy" => {
                        Some((**action).clone())
                    }
                    _ => None,
                });
                match &copy_action {
                    Some(ContextMenuAction::CopyDiffText { visible_ix, region }) => {
                        assert_eq!((*visible_ix, *region), (0, DiffTextRegion::Inline));
                    }
                    _ => panic!("expected lazy CopyDiffText action for streamed preview"),
                }
                host.context_menu_activate_action(
                    copy_action.expect("copy action should exist"),
                    window,
                    cx,
                );
            });
        });
    });

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(long_json.clone())
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.worktree_preview_segments_cache_get(0).is_none(),
            "streamed preview context-menu copy should not populate the styled row cache"
        );
        assert!(
            pane.worktree_preview_text.as_ref() == long_json,
            "streamed preview context-menu copy should keep normal-sized preview text materialized"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup streamed preview context-menu fixture");
}

#[gpui::test]
fn large_file_preview_renders_plain_text_then_upgrades_after_background_syntax(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(60);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_large_file_preview_background_syntax",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("large_preview_background.rs");
    let preview_abs_path = workdir.join(&file_rel);
    let comment_line = "still inside block comment";
    let mut preview_lines = vec![
        "/* start block comment".to_string(),
        comment_line.to_string(),
        "end */".to_string(),
    ];
    preview_lines.extend((3..4_001).map(|ix| format!("let preview_value_{ix}: usize = {ix};")));
    let lines: Arc<Vec<String>> = Arc::new(preview_lines);
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create background preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write background preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                pane.set_full_document_syntax_budget_override_for_tests(rows::DiffSyntaxBudget {
                    foreground_parse: std::time::Duration::ZERO,
                });
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path.clone(),
                    lines,
                    preview_text.len(),
                    cx,
                );
                assert!(
                    pane.worktree_preview_prepared_syntax_document().is_none(),
                    "zero foreground budget should force worktree preview syntax into the background"
                );
            });
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let target_ix = 1usize;
    let (initial_epoch, initial_highlights_hash) = cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let styled = pane
            .worktree_preview_segments_cache_get(target_ix)
            .expect("initial draw should populate the visible fallback preview row cache");
        assert_eq!(
            styled.text.as_ref(),
            comment_line,
            "expected the cached preview row to match the multiline comment text"
        );
        assert!(
            styled.highlights.is_empty(),
            "before the background parse completes, the multiline comment row should render as plain text"
        );
        (pane.worktree_preview_style_cache_epoch, styled.highlights_hash)
    });

    wait_for_main_pane_condition_with_timeout(
        cx,
        &view,
        "large file preview background syntax upgrade",
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.worktree_preview_prepared_syntax_document().is_some()
                && pane.worktree_preview_style_cache_epoch > initial_epoch
                && pane
                    .worktree_preview_segments_cache_get(target_ix)
                    .is_some_and(|styled| {
                        styled.highlights.iter().any(|(range, style)| {
                            range.start == 0
                                && range.end == comment_line.len()
                                && style.color == Some(pane.theme.syntax.comment.into_color())
                        })
                    })
        },
        |pane| {
            let row_cache = pane
                .worktree_preview_segments_cache_get(target_ix)
                .map(styled_debug_info_with_styles);
            format!(
                "prepared_document={:?} style_epoch={} cache_path={:?} row_cache={row_cache:?}",
                pane.worktree_preview_prepared_syntax_document(),
                pane.worktree_preview_style_cache_epoch,
                pane.worktree_preview_segments_cache_path.clone(),
            )
        },
    );

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let styled = pane
            .worktree_preview_segments_cache_get(target_ix)
            .expect("background syntax completion should repopulate the preview row cache");
        assert_ne!(
            styled.highlights_hash, initial_highlights_hash,
            "background syntax should replace the plain-text fallback row styling"
        );
        assert!(
            styled.highlights.iter().any(|(range, style)| {
                range.start == 0
                    && range.end == comment_line.len()
                    && style.color == Some(pane.theme.syntax.comment.into_color())
            }),
            "multiline comment row should upgrade to comment highlighting after background parsing"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup background preview fixture");
}

#[gpui::test]
fn xml_file_preview_renders_syntax_highlights_from_real_document(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(78);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_xml_preview",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("config.xml");
    let preview_abs_path = workdir.join(&file_rel);
    let tag_line = r#"<server port="8080">"#;
    let comment_line = "<!-- configuration -->";
    let tag_line_ix = 1usize;
    let comment_line_ix = 0usize;
    let lines: Arc<Vec<String>> = Arc::new(vec![
        comment_line.to_string(),
        tag_line.to_string(),
        "  <name>app</name>".to_string(),
        "</server>".to_string(),
    ]);
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create XML preview workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write XML preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let lines = Arc::clone(&lines);
            let preview_abs_path = preview_abs_path.clone();
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, preview_text.len(), cx);
            });
        });
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "XML preview syntax render",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_path.as_ref() == Some(&preview_abs_path)
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Xml)
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && pane
                    .worktree_preview_segments_cache_get(comment_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == comment_line
                            && highlights_include_range(styled.highlights.as_ref(), 0..22)
                    })
                && pane
                    .worktree_preview_segments_cache_get(tag_line_ix)
                    .is_some_and(|styled| {
                        styled.text.as_ref() == tag_line
                            && highlights_include_range(styled.highlights.as_ref(), 1..7)
                            && highlights_include_range(styled.highlights.as_ref(), 8..12)
                    })
        },
        |pane| {
            let comment_cached = pane
                .worktree_preview_segments_cache_get(comment_line_ix)
                .map(styled_debug_info);
            let tag_cached = pane
                .worktree_preview_segments_cache_get(tag_line_ix)
                .map(styled_debug_info);
            format!(
                "active={} preview_path={:?} language={:?} prepared={:?} comment_cached={comment_cached:?} tag_cached={tag_cached:?}",
                pane.is_file_preview_active(),
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup XML preview fixture");
}

#[gpui::test]
fn annotate_column_has_a_resize_handle_in_the_file_content_view(cx: &mut gpui::TestAppContext) {
    // The read-only content view drew the annotation column but mounted no drag
    // handle, so only the diff view could resize it.
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(954);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_annotate_resize",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_annotate.rs");
    let lines = Arc::new(vec![
        "fn main() {}".to_string(),
        "fn other() {}".to_string(),
    ]);
    let preview_text = lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create annotate preview workdir");
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write annotate preview fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = workdir.join(&file_rel);
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, preview_abs_path, lines, preview_text.len(), cx);
                pane.set_annotate_enabled(true, cx);
            });
        });
    });
    draw_and_drain_test_window(cx);

    let handle = cx
        .debug_bounds("annotate_resize_handle")
        .expect("the file content view must mount the annotate resize handle");
    let container = cx
        .debug_bounds("worktree_preview_scroll_container")
        .expect("expected `worktree_preview_scroll_container` bounds");
    let column_width = cx.update(|_window, app| {
        view.read(app)
            .diff_renderer
            .read(app)
            .annotate_column_width_px(crate::ui_scale::DEFAULT_UI_SCALE_PERCENT)
    });
    let offset = handle.center().x - container.left();
    assert!(
        (f32::from(offset) - f32::from(column_width)).abs() <= 1.0,
        "the handle must straddle the annotation column's right edge, got {offset:?} for a \
         {column_width:?} column"
    );

    cx.update(|_window, app| {
        view.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                pane.set_annotate_enabled(false, cx);
            });
    });
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("annotate_resize_handle").is_none(),
        "with annotate off there is no column to resize"
    );

    std::fs::remove_dir_all(&workdir).expect("cleanup annotate preview fixture");
}

/// The read-only file view has no selection of its own, so the row the match
/// cursor is on has to be washed differently from the rest — otherwise stepping
/// through matches with Enter/F3 changes nothing the reader can see.
#[gpui::test]
fn file_preview_search_marks_the_current_match_differently_from_the_rest(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(4711);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_search_current",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview.rs");
    let lines: Arc<Vec<String>> = Arc::new(vec![
        "let needle = 1;".to_string(),
        "fn plain() {}".to_string(),
        "let needle = 2;".to_string(),
    ]);
    let preview_text = lines.join("\n");

    let _ = std::fs::create_dir_all(&workdir);
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write preview fixture file");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let workdir = workdir.clone();
            let file_rel = file_rel.clone();
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    workdir.join(&file_rel),
                    lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.is_file_preview_active(),
            "this test is about the read-only view"
        );
    });

    // Through the input, not by assigning the query: its observer is what clears
    // the row style cache, and a row cached before the query carries no wash.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.diff_search_active = true;
                pane.diff_search_input
                    .update(cx, |input, cx| input.set_text("needle", cx));
            });
        });
    });
    cx.run_until_parked();
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                pane.diff_search_recompute_matches_and_scroll_to_first();
            });
        });
    });

    /// The background painted over `needle` on `line`, or `None` when that row
    /// painted no wash at all.
    fn wash_on(records: &[rows::DiffPaintRecord], line: usize) -> Option<gpui::Hsla> {
        records
            .iter()
            .filter(|record| record.visible_ix == line && record.region == DiffTextRegion::Inline)
            .flat_map(|record| record.highlights.iter())
            .find(|(range, _, background)| *range == (4..10) && background.is_some())
            .and_then(|(_, _, background)| *background)
    }

    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            rows::clear_diff_paint_log_for_tests();
            window.refresh();
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        rows::diff_paint_log_for_tests()
    };

    let (plain_wash, current_wash) = cx.update(|_window, app| {
        let theme = view.read(app).diff_renderer.read(app).theme;
        (
            theme.colors.editor.search_match_background.into_color(),
            theme.colors.editor.selection_background.into_color(),
        )
    });

    let records = draw(cx);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_search_matches,
            vec![0, 2],
            "both needles must be found"
        );
        assert_eq!(pane.diff_search_current_match_row(), Some(0));
    });
    assert_eq!(
        wash_on(&records, 0),
        Some(current_wash),
        "the first match is the current one and wears the selection token"
    );
    assert_eq!(
        wash_on(&records, 2),
        Some(plain_wash),
        "the other match keeps the plain search wash"
    );

    // Stepping has to move the emphasis, not just the scroll.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer
                .update(cx, |pane, _cx| pane.diff_search_next_match());
        });
    });
    let records = draw(cx);
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app)
                .diff_renderer
                .read(app)
                .diff_search_current_match_row(),
            Some(2)
        );
    });
    assert_eq!(
        wash_on(&records, 2),
        Some(current_wash),
        "the emphasis follows the cursor to the second match"
    );
    assert_eq!(
        wash_on(&records, 0),
        Some(plain_wash),
        "and the row it left behind goes back to the plain wash — the cached \
         styled row must not keep painting it as current"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

/// The read-only file preview scrolls sideways to a match too.
///
/// Same reveal as the diff — both paint through `diff_canvas` and leave the
/// hitbox it measures against — but on its own scroll handle.
#[gpui::test]
fn file_preview_search_scrolls_sideways_to_a_match_far_along_a_line(cx: &mut gpui::TestAppContext) {
    // Measures Compact layout; a fresh session now defaults to Comfortable.
    cx.update(crate::appearance::pin_compact_for_test);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    cx.simulate_resize(gpui::size(px(900.0), px(600.0)));

    let repo_id = gitcomet_state::model::RepoId(4712);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_search_hscroll",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("wide.rs");
    let mut rows: Vec<String> = (0..60).map(|ix| format!("fn line_{ix}() {{}}")).collect();
    // Start outside the virtualized viewport, with the needle also well past
    // its right edge. The search has to wait for the newly visible line's width.
    rows.push(format!("// {}needle", "pad ".repeat(200)));
    let lines: Arc<Vec<String>> = Arc::new(rows);
    let preview_text = lines.join("\n");

    let _ = std::fs::create_dir_all(&workdir);
    std::fs::write(workdir.join(&file_rel), &preview_text).expect("write preview fixture file");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                gitcomet_core::domain::DiffArea::Staged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let workdir = workdir.clone();
            let file_rel = file_rel.clone();
            let lines = Arc::clone(&lines);
            this.diff_renderer.update(cx, |pane, cx| {
                pane.diff_word_wrap = false;
                set_ready_worktree_preview(
                    pane,
                    workdir.join(&file_rel),
                    lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.is_file_preview_active());
        assert_eq!(
            pane.worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .max_offset()
                .x,
            px(0.0),
            "the long line must start outside the measured viewport"
        );
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.diff_search_active = true;
                pane.diff_search_query = "needle".into();
                pane.diff_search_input
                    .update(cx, |input, cx| input.set_text("needle", cx));
                pane.diff_search_recompute_matches_and_scroll_to_first();
                cx.notify();
            });
        });
    });
    // The vertical jump lands and the row paints, then the sideways reveal reads
    // the hitbox that paint left behind.
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(
            pane.diff_search_matches.len(),
            1,
            "expected the long line to be the only match, got {:?}",
            pane.diff_search_matches
        );
        let handle = pane.worktree_preview_scroll.0.borrow().base_handle.clone();
        // Virtualized lines acquire their width when they enter the viewport.
        // The search must reveal the long line before its overflow is known.
        assert!(
            handle.max_offset().x > px(0.0),
            "the fixture must overflow sideways for this to mean anything; max={:?}",
            handle.max_offset()
        );
        assert!(
            handle.offset().x < px(0.0),
            "expected the preview to scroll right to the match, x stayed at {:?}",
            handle.offset(),
        );
        assert_eq!(pane.diff_search_horizontal_reveal, None);
    });

    let _ = std::fs::remove_dir_all(&workdir);
}

/// A click landing before the preview's document is built must be replayed when
/// it lands, not silently dropped.
///
/// The preview arm of the pair lookup used to report a cold document as
/// `Unavailable` where the file-diff arms report `Pending`, so no pending click
/// was recorded -- and the preview's own background prepare never called the
/// replay. Clicking a bracket during warm-up did nothing at all, and only a
/// second click worked.
#[gpui::test]
fn preview_click_before_the_document_lands_is_replayed(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(919);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_replay_json",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_replay.json");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "{".to_string(),
        r#"  "items": [1, 2],"#.to_string(),
        r#"  "name": "x""#.to_string(),
        "}".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview replay workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write preview replay fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });

    // Line 1 is `  "items": [1, 2],`: the brackets sit at columns 11 and 16.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        1,
        DiffTextRegion::Inline,
        11..12,
        "preview replay bracket hitbox",
    );

    // Drop the prepared document to reproduce the warm-up window, and click
    // without a redraw in between that would rebuild it first.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.prepared_syntax_documents.clear();
                assert!(
                    pane.worktree_preview_prepared_syntax_document().is_none(),
                    "the probe needs a genuinely cold preview document"
                );
                pane.begin_diff_text_selection(1, DiffTextRegion::Inline, click, cx);
                assert!(
                    pane.diff_text_pair_match_for_tests().is_none(),
                    "there is no document yet, so the click cannot resolve now"
                );
                assert!(
                    pane.diff_text_pending_syntax_click.is_some(),
                    "but it must be recorded as pending so it can be replayed"
                );
            });
        });
    });

    // The preview builds its document exactly here -- the same call the pane
    // makes when a preview becomes ready -- and the replay hangs off it.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.refresh_worktree_preview_syntax_document(cx)
            });
        });
    });
    cx.run_until_parked();

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.worktree_preview_prepared_syntax_document().is_some(),
            "the preview should have rebuilt its document"
        );
        let pair = pane
            .diff_text_pair_match_for_tests()
            .expect("the pending click should be replayed once the document lands");
        assert_eq!(
            pair.spans
                .iter()
                .map(|span| (span.source_visible_ix, span.range.clone()))
                .collect::<Vec<_>>(),
            vec![(1, 11..12), (1, 16..17)],
            "and it resolves to the pair the original click was on"
        );
    });

    let _ = std::fs::remove_dir_all(&workdir);
}

/// The read-only preview of a template, where clicking a tag lit nothing.
///
/// Same markup as `file_preview_click_lights_whole_html_tags_across_lines`, only
/// wrapped in `{% if %}` so it arrives as a combined injection instead of being
/// the host grammar's own tree. That one difference was the whole bug: the
/// editor pairs it, and this view did not.
#[gpui::test]
fn file_preview_click_lights_whole_tags_in_a_template(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(921);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_pair_njk",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_pair.njk");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "{% if shown %}".to_string(),
        r#"<div class="card">"#.to_string(),
        "  <span>hi</span>".to_string(),
        "</div>".to_string(),
        "{% endif %}".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview njk workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write preview njk fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "template preview prepared syntax",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_syntax_language == Some(rows::DiffSyntaxLanguage::Jinja)
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            (
                pane.is_file_preview_active(),
                pane.worktree_preview_syntax_language,
                pane.worktree_preview_prepared_syntax_document().is_some(),
            )
        },
    );

    // The element name in the start tag on line 1.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        1,
        DiffTextRegion::Inline,
        1..4,
        "template preview pair tag hitbox",
    );
    simulate_counted_click(cx, click, 1);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let pair = pane
            .diff_text_pair_match_for_tests()
            .expect("clicking inside `<div ...>` in a template should light the element");
        assert_eq!(pair.kind, rows::SyntaxPairKind::Tag);
        assert_eq!(
            pair.spans
                .iter()
                .map(|span| (span.source_visible_ix, span.range.clone()))
                .collect::<Vec<_>>(),
            vec![(1, 0..18), (3, 0..6)],
            "the whole start tag on line 1 and its closing tag on line 3"
        );

        assert_eq!(
            pane.diff_text_local_pair_ranges(1, DiffTextRegion::Inline)
                .into_vec(),
            vec![0..18]
        );
        assert_eq!(
            pane.diff_text_local_pair_ranges(3, DiffTextRegion::Inline)
                .into_vec(),
            vec![0..6]
        );
        assert!(
            pane.diff_text_local_pair_ranges(2, DiffTextRegion::Inline)
                .is_empty()
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup preview njk fixture");
}

/// Occurrences inside an injected region, in the read-only preview.
///
/// A `<script>` body is one opaque leaf to the HTML grammar, so clicking a name
/// there found no token at all and lit nothing. Deliberately a plain `.html`, to
/// show the gap was never specific to templates.
#[gpui::test]
fn file_preview_click_lights_every_use_of_a_name_in_a_script(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(922);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_script_occurrences",
        std::process::id()
    ));
    let file_rel = std::path::PathBuf::from("preview_script.html");
    let preview_abs_path = workdir.join(&file_rel);
    let preview_lines: Arc<Vec<String>> = Arc::new(vec![
        "<script>".to_string(),
        "const total = 1;".to_string(),
        "report(total);".to_string(),
        "</script>".to_string(),
    ]);
    let preview_text = preview_lines.join("\n");

    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview script workdir");
    std::fs::write(&preview_abs_path, &preview_text).expect("write preview script fixture");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                file_rel.clone(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let preview_abs_path = preview_abs_path.clone();
            let preview_lines = Arc::clone(&preview_lines);
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(
                    pane,
                    preview_abs_path,
                    preview_lines,
                    preview_text.len(),
                    cx,
                );
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "script preview prepared syntax",
        |pane| {
            pane.is_file_preview_active()
                && pane.worktree_preview_prepared_syntax_document().is_some()
        },
        |pane| {
            (
                pane.is_file_preview_active(),
                pane.worktree_preview_prepared_syntax_document().is_some(),
            )
        },
    );

    // `total` on line 1, inside the JavaScript body.
    let click = wait_for_diff_text_click_position_for_offset_range(
        cx,
        &view,
        1,
        DiffTextRegion::Inline,
        6..11,
        "script occurrence hitbox",
    );
    simulate_counted_click(cx, click, 1);

    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let occurrences = pane.diff_text_occurrences_for_tests();
        let rows: Vec<usize> = occurrences.iter().map(|(row, _)| *row).collect();
        assert!(
            rows.contains(&1) && rows.contains(&2),
            "both uses of `total` inside the script body should light: {occurrences:?}"
        );
        assert!(
            !pane
                .diff_text_local_occurrence_ranges(2, DiffTextRegion::Inline)
                .is_empty(),
            "the second use must reach the paint path too"
        );
    });

    std::fs::remove_dir_all(&workdir).expect("cleanup preview script fixture");
}

/// `helpers.ts` as another program left it while the preview showed a different
/// file; `helpers_ts_before_insert` is the file as first shown.
const HELPERS_TS_AFTER_INSERT: &str = crate::view::test_support::TS_COMPILER_OPTIONS_HELPERS;

/// The same file without rows 14-15.
fn helpers_ts_before_insert() -> String {
    HELPERS_TS_AFTER_INSERT
        .split('\n')
        .filter(|line| !line.contains("alwaysStrict=false") && !line.contains("ignoreDeprecations"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn select_untracked_preview_file(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    workdir: &Path,
    file_rel: &Path,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, workdir);
            set_test_file_status(
                &mut repo,
                file_rel.to_path_buf(),
                gitcomet_core::domain::FileStatusKind::Untracked,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
}

/// Shows `text` from disk at `path` with its parse applied to every row.
fn wait_for_parsed_untracked_preview(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    path: &Path,
    text: &str,
) {
    wait_for_main_pane_condition_with_timeout(
        cx,
        view,
        &format!("parsed preview of {}", path.display()),
        BACKGROUND_SYNTAX_MAIN_PANE_WAIT_TIMEOUT,
        |pane| {
            pane.worktree_preview_path.as_deref() == Some(path)
                && pane.worktree_preview_text.as_ref() == text
                && pane.worktree_preview_prepared_syntax_document().is_some()
                && (0..text.split('\n').count())
                    .all(|ix| pane.worktree_preview_segments_cache_get(ix).is_some())
        },
        |pane| {
            (
                pane.worktree_preview_path.clone(),
                pane.worktree_preview_text.len(),
                pane.worktree_preview_prepared_syntax_document(),
            )
        },
    );
}

fn select_with_ready_untracked_preview(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    workdir: &Path,
    file_rel: &Path,
    text: &str,
) {
    select_untracked_preview_file(cx, view, repo_id, workdir, file_rel);
    let path = workdir.join(file_rel);
    let lines: Arc<Vec<String>> = Arc::new(text.split('\n').map(str::to_owned).collect());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                set_ready_worktree_preview(pane, path, lines, text.len(), cx);
            });
        });
    });
}

fn force_background_preview_parses(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                pane.set_full_document_syntax_budget_override_for_tests(rows::DiffSyntaxBudget {
                    foreground_parse: std::time::Duration::ZERO,
                });
            });
        });
    });
}

fn preview_path(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) -> Option<std::path::PathBuf> {
    cx.update(|_window, app| {
        view.read(app)
            .diff_renderer
            .read(app)
            .worktree_preview_path
            .clone()
    })
}

/// Rows of the preview whose colours differ from a parse of `text` of its own.
fn preview_rows_coloured_unlike_a_fresh_parse(pane: &DiffRenderer, text: &str) -> Vec<String> {
    fresh_document_line_snapshots(pane.theme, rows::DiffSyntaxLanguage::TypeScript, text)
        .into_iter()
        .enumerate()
        .filter_map(|(ix, expected)| {
            let Some(styled) = pane.worktree_preview_segments_cache_get(ix) else {
                return Some(format!("row {}: not painted", ix + 1));
            };
            let painted = LineSyntaxSnapshot {
                text: styled.text.to_string(),
                syntax: styled
                    .highlights
                    .iter()
                    .filter(|(_, style)| style.background_color.is_none())
                    .map(|(range, style)| (range.clone(), style.color))
                    .collect(),
            };
            (painted != expected).then(|| {
                format!(
                    "row {}\n  painted  {painted:?}\n  expected {expected:?}",
                    ix + 1
                )
            })
        })
        .collect()
}

fn assert_preview_coloured_as_after_insert(pane: &DiffRenderer) {
    let comment = pane.theme.syntax.comment.into_color();
    let row_14 = pane
        .worktree_preview_segments_cache_get(13)
        .expect("row 14 should be painted");
    let comment_start = row_14.text.find("//").expect("row 14 holds a line comment");
    assert!(
        (comment_start..row_14.text.len()).all(|ix| row_14
            .highlights
            .iter()
            .any(|(range, style)| range.contains(&ix) && style.color == Some(comment))),
        "row 14 should be coloured as a comment: {:?}",
        styled_debug_info_with_styles(row_14)
    );
    let wrong = preview_rows_coloured_unlike_a_fresh_parse(pane, HELPERS_TS_AFTER_INSERT);
    assert!(
        wrong.is_empty(),
        "rows not coloured from the file on screen:\n{}",
        wrong.join("\n")
    );
}

fn preview_fixture_workdir(name: &str) -> std::path::PathBuf {
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_ui_test_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(&workdir).expect("create preview workdir");
    std::fs::write(workdir.join("helpers.ts"), helpers_ts_before_insert())
        .expect("write helpers.ts");
    std::fs::write(workdir.join("other.ts"), OTHER_TS).expect("write other.ts");
    workdir
}

const OTHER_TS: &str = "export const other = 1";

#[gpui::test]
fn untracked_preview_recolours_a_file_rewritten_while_another_file_was_shown(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(391);
    let workdir = preview_fixture_workdir("preview_rewritten_while_away");
    let helpers = Path::new("helpers.ts");
    let other = Path::new("other.ts");

    select_untracked_preview_file(cx, &view, repo_id, &workdir, helpers);
    wait_for_parsed_untracked_preview(
        cx,
        &view,
        &workdir.join(helpers),
        &helpers_ts_before_insert(),
    );
    select_untracked_preview_file(cx, &view, repo_id, &workdir, other);
    wait_for_parsed_untracked_preview(cx, &view, &workdir.join(other), OTHER_TS);

    std::fs::write(workdir.join(helpers), HELPERS_TS_AFTER_INSERT).expect("rewrite helpers.ts");
    select_untracked_preview_file(cx, &view, repo_id, &workdir, helpers);
    wait_for_parsed_untracked_preview(cx, &view, &workdir.join(helpers), HELPERS_TS_AFTER_INSERT);

    cx.update(|_window, app| {
        assert_preview_coloured_as_after_insert(view.read(app).diff_renderer.read(app));
    });
    std::fs::remove_dir_all(&workdir).expect("cleanup preview workdir");
}

#[gpui::test]
fn late_background_parse_does_not_colour_a_rewritten_preview(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(392);
    let workdir = preview_fixture_workdir("preview_late_background_parse");
    let helpers = Path::new("helpers.ts");
    let other = Path::new("other.ts");

    // The first version's parse is still running when the user moves on, and
    // lands while the other file is shown.
    force_background_preview_parses(cx, &view);
    select_with_ready_untracked_preview(
        cx,
        &view,
        repo_id,
        &workdir,
        helpers,
        &helpers_ts_before_insert(),
    );
    select_untracked_preview_file(cx, &view, repo_id, &workdir, other);
    assert_ne!(
        preview_path(cx, &view),
        Some(workdir.join(helpers)),
        "the switch should drop the helpers.ts preview first"
    );
    cx.run_until_parked();

    std::fs::write(workdir.join(helpers), HELPERS_TS_AFTER_INSERT).expect("rewrite helpers.ts");
    select_untracked_preview_file(cx, &view, repo_id, &workdir, helpers);
    wait_for_parsed_untracked_preview(cx, &view, &workdir.join(helpers), HELPERS_TS_AFTER_INSERT);

    cx.update(|_window, app| {
        assert_preview_coloured_as_after_insert(view.read(app).diff_renderer.read(app));
    });
    std::fs::remove_dir_all(&workdir).expect("cleanup preview workdir");
}

#[gpui::test]
fn returning_to_an_unchanged_preview_reuses_its_background_parse(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(393);
    let workdir = preview_fixture_workdir("preview_reuses_left_behind_parse");
    let helpers = Path::new("helpers.ts");
    let text = helpers_ts_before_insert();

    force_background_preview_parses(cx, &view);
    select_with_ready_untracked_preview(cx, &view, repo_id, &workdir, helpers, &text);
    select_untracked_preview_file(cx, &view, repo_id, &workdir, Path::new("other.ts"));
    assert_ne!(
        preview_path(cx, &view),
        Some(workdir.join(helpers)),
        "the switch should drop the helpers.ts preview first"
    );
    cx.run_until_parked();

    // Same text again: the parse that finished while away must serve it at once,
    // even with no foreground budget, rather than a second full parse.
    select_with_ready_untracked_preview(cx, &view, repo_id, &workdir, helpers, &text);
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(
            pane.worktree_preview_prepared_syntax_document().is_some(),
            "the parse that landed while another file was shown should be reused"
        );
    });
    std::fs::remove_dir_all(&workdir).expect("cleanup preview workdir");
}

#[gpui::test]
fn revisiting_previews_keeps_one_cached_parse_per_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(394);
    let workdir = preview_fixture_workdir("preview_revisits_one_parse_per_file");
    let helpers = Path::new("helpers.ts");
    let other = Path::new("other.ts");
    let helpers_text = helpers_ts_before_insert();

    for _ in 0..3 {
        select_untracked_preview_file(cx, &view, repo_id, &workdir, helpers);
        wait_for_parsed_untracked_preview(cx, &view, &workdir.join(helpers), &helpers_text);
        select_untracked_preview_file(cx, &view, repo_id, &workdir, other);
        wait_for_parsed_untracked_preview(cx, &view, &workdir.join(other), OTHER_TS);
    }

    // Every visit has its own rev; older ones must not pile up in the pane's
    // bounded map, where eviction picks an arbitrary, possibly live, entry.
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        for file in [helpers, other] {
            let path = workdir.join(file);
            let cached = pane
                .prepared_syntax_documents
                .keys()
                .filter(|key| {
                    key.view_mode == PreparedSyntaxViewMode::WorktreePreview
                        && key.file_path == path
                })
                .count();
            assert_eq!(cached, 1, "cached preview parses of {}", path.display());
        }
    });
    std::fs::remove_dir_all(&workdir).expect("cleanup preview workdir");
}

/// Unrelated documents can push the visible preview's document out of the
/// shared caches. The preview asks for it again and recolours the rows it
/// styled meanwhile, whether the parse fits a frame or runs in the background.
#[gpui::test]
fn preview_recovers_a_document_dropped_by_the_shared_caches(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(397);
    let workdir = preview_fixture_workdir("preview_recovers_dropped_document");
    let helpers = Path::new("helpers.ts");
    let path = workdir.join(helpers);
    let text = helpers_ts_before_insert();
    select_untracked_preview_file(cx, &view, repo_id, &workdir, helpers);
    wait_for_parsed_untracked_preview(cx, &view, &path, &text);

    let mut unrelated = 0usize;
    for background in [false, true] {
        if background {
            force_background_preview_parses(cx, &view);
        }
        let document = cx.update(|_window, app| {
            view.read(app)
                .diff_renderer
                .read(app)
                .worktree_preview_prepared_syntax_document()
                .expect("the preview starts with its document")
        });
        // Checking availability refreshes the document in the shared caches,
        // so each check is followed by more documents than those hold recent.
        while rows::prepared_diff_syntax_document_is_available(document) {
            for _ in 0..16 {
                let source = format!("export const unrelated_{unrelated} = {unrelated};\n");
                let (shared, line_starts) = shared_text_and_line_starts(&source);
                let parsed = rows::prepare_diff_syntax_document_in_background_text_with_reuse(
                    rows::DiffSyntaxLanguage::TypeScript,
                    rows::DiffSyntaxMode::Auto,
                    shared,
                    line_starts,
                    None,
                    None,
                )
                .expect("unrelated document");
                let _ = rows::inject_background_prepared_diff_syntax_document(parsed);
                unrelated += 1;
            }
            assert!(unrelated < 50_000, "could not evict the preview document");
        }
        // Rows scrolled into view now are styled without the document.
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.diff_renderer.update(cx, |pane, cx| {
                    pane.worktree_preview_segments_cache.clear();
                    cx.notify();
                });
            });
        });

        wait_for_parsed_untracked_preview(cx, &view, &path, &text);
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            let wrong = preview_rows_coloured_unlike_a_fresh_parse(pane, &text);
            assert!(
                wrong.is_empty(),
                "rows kept the colours they had without the document (background={background}):\n{}",
                wrong.join("\n")
            );
        });
    }
    std::fs::remove_dir_all(&workdir).expect("cleanup preview workdir");
}

#[gpui::test]
fn an_added_files_header_keeps_the_diff_mode_menu_and_hides_layout_controls(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(393);
    let workdir = preview_fixture_workdir("preview_header_keeps_diff_controls");
    let file = Path::new("added.ts");
    let text = "export const added = 1;\n";
    std::fs::write(workdir.join(file), text).expect("write the fixture file");

    select_with_ready_untracked_preview(cx, &view, repo_id, &workdir, file, text);
    draw_and_drain_test_window(cx);

    // The stream's toggle still lives in the mode menu.
    assert!(cx.debug_bounds("diff_content_mode_header").is_some());
    for control in ["diff_view_toggle", "diff_inline", "diff_split"] {
        assert!(cx.debug_bounds(control).is_none(), "{control}");
    }
    let renderer = diff_renderer(cx, &view);
    cx.update(|window, app| {
        window.focus(&renderer.read(app).diff_panel_focus_handle.clone(), app);
    });
    let mode = cx.update(|_, app| renderer.read(app).diff_view);
    for key in ["alt-s", "alt-i"] {
        cx.simulate_keystrokes(key);
        draw_and_drain_test_window(cx);
        cx.update(|_, app| {
            let pane = renderer.read(app);
            assert_eq!(pane.diff_view, mode, "{key}");
            assert!(pane.is_file_preview_active());
        });
    }
    let before = cx.update(|_, app| renderer.read(app).annotate_enabled);
    cx.simulate_keystrokes("alt-b");
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.update(|_, app| renderer.read(app).annotate_enabled),
        !before
    );
}
