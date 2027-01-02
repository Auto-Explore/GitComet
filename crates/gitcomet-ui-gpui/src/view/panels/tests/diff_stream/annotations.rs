use super::previews::load_section;
use super::*;
use gitcomet_core::domain::{BlameSource, DiffPreviewTextSide, FileDiffText};
use gitcomet_core::services::BlameLine;
use gitcomet_ui_kit::test_support::VisualTestContext;

fn long_file(
    cx: &mut gpui::TestAppContext,
    side: Option<DiffPreviewTextSide>,
    layout: DiffViewMode,
    blame: bool,
) -> (gpui::Entity<GitCometView>, &mut VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let path = "workspace.js";
    let paths = std::iter::once(path.into())
        .chain((0..10).map(|ix| format!("z{ix}.rs")))
        .collect::<Vec<_>>();
    apply_state(cx, &view, stream_state(&paths, path));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(layout, cx);
            root.set_diff_content_mode(DiffContentMode::Full, cx);
        })
    });
    draw_and_drain_test_window(cx);
    if blame {
        let button = cx.debug_bounds("diff_stream_section_blame_0").unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
    }
    load_section(cx, &view, path, |diff| {
        diff.one_sided_side = side;
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            path.into(),
            (side != Some(DiffPreviewTextSide::New))
                .then(|| format!("//{}\n{}", "a".repeat(300), "let a = 1;\n".repeat(251))),
            (side != Some(DiffPreviewTextSide::Old))
                .then(|| format!("//{}\n{}", "b".repeat(300), "let a = 2;\n".repeat(251))),
        ))));
        if blame {
            diff.blame_path = Some(path.into());
            diff.blame_source = Some(BlameSource::WorkingTree(DiffArea::Unstaged));
            diff.blame = Loadable::Ready(Arc::new(
                (0..252)
                    .map(|ix| BlameLine {
                        commit_id: Arc::from(if ix < 120 { "aaa" } else { "bbb" }),
                        author: Arc::from("Jane Doe"),
                        author_time_unix: Some(1_700_000_000),
                        summary: Arc::from("Update workspace"),
                        body: None,
                        line: String::new(),
                        prior_exists: true,
                        source_path: None,
                        prior_commit: None,
                    })
                    .collect(),
            ));
        }
    });
    wait_until(cx, "long file rows", |cx| {
        cx.update(|_, app| renderers_of(&view, app)[0].read(app).diff_visible_len() >= 252)
    });
    draw_and_drain_test_window(cx);
    (view, cx)
}

#[gpui::test]
fn whole_file_changes_mark_the_gutter_and_leave_the_body_neutral(cx: &mut gpui::TestAppContext) {
    for side in [DiffPreviewTextSide::New, DiffPreviewTextSide::Old] {
        let (view, cx) = long_file(cx, Some(side), DiffViewMode::Inline, false);
        scroll_stream_to(cx, &view, px(2300.0));
        let stream = cx.debug_bounds("diff_stream").unwrap();
        cx.update(|window, app| {
            rows::clear_diff_paint_log_for_tests();
            let _ = window.draw(app);
            let theme = renderers_of(&view, app)[0].read(app).theme;
            let rows = rows::diff_paint_log_for_tests();
            assert!(rows.len() > 5);
            for row in &rows {
                assert_eq!(
                    row.row_bg.unwrap_or(theme.colors.surface.canvas),
                    theme.colors.editor.background,
                    "{side:?} row {}",
                    row.visible_ix,
                );
            }
            let color = match side {
                DiffPreviewTextSide::New => theme.colors.status.success.foreground,
                DiffPreviewTextSide::Old => theme.colors.status.danger.foreground,
            };
            let scale = window.scale_factor();
            let at = stream.center().y;
            assert!(
                gitcomet_ui_kit::test_support::painted_quads(window)
                    .iter()
                    .any(|quad| {
                        quad.background == color.into()
                            && quad.bounds.size.width.0 <= 4.0 * scale
                            && (quad.bounds.left().0 - f32::from(stream.left()) * scale).abs()
                                <= 2.0
                            && quad.bounds.top().0 <= f32::from(at) * scale
                            && quad.bounds.bottom().0 >= f32::from(at) * scale
                    }),
                "{side:?} gutter"
            );
        });
    }
}

#[gpui::test]
fn the_blame_resize_handle_stays_centered_below_the_pinned_heading(cx: &mut gpui::TestAppContext) {
    for layout in [DiffViewMode::Inline, DiffViewMode::Split] {
        let (view, cx) = long_file(cx, None, layout, true);
        for offset in [px(37.0), px(2379.0)] {
            scroll_stream_to(cx, &view, offset);
            let stream = cx.debug_bounds("diff_stream").unwrap();
            let heading = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
            let grip = cx.debug_bounds("annotate_resize_handle").unwrap();
            let middle = (heading.bottom() + stream.bottom()) / 2.0;
            assert!(
                (grip.center().y - middle).abs() <= px(8.0),
                "{layout:?} at {offset:?}, grip {grip:?}, visible center {middle:?}"
            );
        }
        let next = stream_scroll(cx, &view).1[1];
        scroll_stream_to(cx, &view, next - px(180.0));
        let stream = cx.debug_bounds("diff_stream").unwrap();
        let heading = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
        let grip = cx.debug_bounds("annotate_resize_handle").unwrap();
        let bottom = stream.top() + next - stream_scroll(cx, &view).0;
        assert!(bottom < stream.bottom());
        assert!((grip.center().y - (heading.bottom() + bottom) / 2.0).abs() <= px(8.0));
    }
}

#[gpui::test]
fn only_the_hovered_files_grip_lights_up_in_its_visible_middle(cx: &mut gpui::TestAppContext) {
    let (view, cx) = long_file(cx, None, DiffViewMode::Inline, true);
    let next = stream_scroll(cx, &view).1[1];
    scroll_stream_to(cx, &view, next - px(180.0));
    load_section(cx, &view, "z0.rs", |diff| {
        diff.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
            "z0.rs".into(),
            Some("fn before() {}\n".repeat(80)),
            Some("fn after() {}\n".repeat(80)),
        ))));
    });
    let first = cx.debug_bounds("annotate_resize_handle").unwrap();
    let button = cx.debug_bounds("diff_stream_section_blame_1").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.update(|_, app| {
        renderers_of(&view, app)
            .iter()
            .take(2)
            .all(|pane| pane.read(app).annotation_active())
    }));
    cx.simulate_mouse_move(first.center(), None, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.update(|window, app| {
        let _ = window.draw(app);
        let color = components::resize_grip_hover_tint(renderers_of(&view, app)[0].read(app).theme);
        let scale = window.scale_factor();
        let grips: Vec<_> = gitcomet_ui_kit::test_support::painted_quads(window)
            .iter()
            .filter(|quad| {
                quad.background == color.into()
                    && (quad.bounds.size.width.0 - 4.0 * scale).abs() <= 1.0
            })
            .map(|quad| quad.bounds)
            .collect();
        assert_eq!(grips.len(), 1, "{grips:?}");
        let middle = (grips[0].top().0 + grips[0].bottom().0) / 2.0;
        assert!((middle - f32::from(first.center().y) * scale).abs() <= 1.0);
    });
}

#[gpui::test]
fn a_narrow_split_keeps_the_blame_grip_inside_the_left_column(cx: &mut gpui::TestAppContext) {
    let (view, cx) = long_file(cx, None, DiffViewMode::Split, true);
    scroll_stream_to(cx, &view, px(2300.0));
    let renderer = cx.update(|_, app| renderers_of(&view, app)[0].clone());
    let resize_split = |cx: &mut VisualTestContext, ratio| {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.diff_split_ratio = ratio;
                cx.notify();
            })
        });
        draw_and_drain_test_window(cx);
    };
    let original = cx.debug_bounds("annotate_resize_handle").unwrap();
    resize_split(cx, 0.1);
    let narrow = cx.debug_bounds("annotate_resize_handle").unwrap();
    let column = cx.update(|_, app| {
        renderer
            .read(app)
            .diff_scroll
            .0
            .borrow()
            .base_handle
            .bounds()
    });
    assert!(column.size.width < px(300.0), "{column:?}");
    assert!(narrow.right() < column.right(), "{narrow:?} in {column:?}");
    assert_eq!(narrow.center().y, original.center().y);
    resize_split(cx, 0.5);
    assert_eq!(cx.debug_bounds("annotate_resize_handle").unwrap(), original);
    resize_split(cx, 0.1);
    drag_annotate_handle(cx, -12.0);
    let dragged = cx.debug_bounds("annotate_resize_handle").unwrap();
    assert!((narrow.center().x - dragged.center().x - px(12.0)).abs() < px(1.0));
    assert_eq!(dragged.center().y, narrow.center().y);
}

#[gpui::test]
fn horizontal_scroll_keeps_the_blame_column_and_resize_handle_together(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = long_file(
        cx,
        Some(DiffPreviewTextSide::New),
        DiffViewMode::Inline,
        true,
    );
    scroll_stream_to(cx, &view, px(1675.0));
    let before = cx.debug_bounds("annotate_resize_handle").unwrap().center();
    let renderer = cx.update(|_, app| renderers_of(&view, app)[0].clone());
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let handle = pane.diff_scroll.0.borrow().base_handle.clone();
            assert!(handle.max_offset().x > px(400.0));
            handle.set_offset(point(-px(370.0), px(0.0)));
            cx.notify();
        })
    });
    draw_and_drain_test_window(cx);
    let grip = cx.debug_bounds("annotate_resize_handle").unwrap();
    assert_eq!(grip.center(), before);
    let header = cx.debug_bounds("diff_stream_pinned_heading").unwrap();
    let label = point(header.left() + px(149.0), header.bottom() + px(6.0));
    cx.simulate_mouse_move(label, None, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.update(|_, app| renderer.read(app).blame_annot_hover.is_some()));
    drag_annotate_handle(cx, -37.0);
    let after = cx.debug_bounds("annotate_resize_handle").unwrap();
    assert!((after.center().x - (before.x - px(37.0))).abs() < px(1.0));
    assert_eq!(after.center().y, before.y);
    assert_eq!(stream_scroll(cx, &view).0, px(1675.0));
}

#[gpui::test]
fn the_blame_message_stays_interactive_at_the_top_of_a_scrolled_block(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = long_file(
        cx,
        Some(DiffPreviewTextSide::New),
        DiffViewMode::Inline,
        true,
    );
    let renderer = cx.update(|_, app| renderers_of(&view, app)[0].clone());
    cx.update(|_, app| assert!(renderer.read(app).blame_render_ctx_for_test().is_some()));
    for offset in [px(0.0), px(1675.0), px(3939.0)] {
        scroll_stream_to(cx, &view, offset);
        let header = cx
            .debug_bounds(if offset == px(0.0) {
                "diff_stream_selected_heading"
            } else {
                "diff_stream_pinned_heading"
            })
            .unwrap();
        let position = point(header.left() + px(149.0), header.bottom() + px(6.0));
        cx.simulate_mouse_move(position, None, Modifiers::default());
        draw_and_drain_test_window(cx);
        let hovered = cx.update(|_, app| renderer.read(app).blame_annot_hover);
        assert!(
            hovered.is_some(),
            "no blame at {position:?} after {offset:?}"
        );
        cx.simulate_mouse_move(header.center(), None, Modifiers::default());
        draw_and_drain_test_window(cx);
    }
}

#[test]
fn only_live_history_sections_can_navigate_from_blame() {
    use crate::view::pane_store::{BlameNavigation, DiffBinding, PaneStore};
    use gitcomet_core::domain::CommitId;
    use gitcomet_state::diff_session::{DiffStreamMsg, DiffViewId, StreamOwner};

    let (store, _events) = AppStore::new_test(Arc::new(TestBackend));
    let store = Arc::new(store);
    let initial = stream_state(&["first.rs".into(), "second.rs".into()], "first.rs");
    let repo = &initial.repos[0];
    let repo_id = repo.id;
    let lifetime = repo.lifetime();
    let target = DiffTarget::working_tree("second.rs".into(), DiffArea::Unstaged);
    store.replace_snapshot_for_test(initial);
    let open = |owner| {
        let view = DiffViewId::next();
        let mut pane = PaneStore::from(store.clone());
        pane.bind(
            DiffBinding {
                repo_id,
                lifetime,
                view,
            },
            Default::default(),
        );
        store.dispatch(DiffStreamMsg::Window {
            repo_id,
            lifetime,
            owner,
            open: vec![(view, target.clone())],
            close: vec![],
        });
        store.barrier_for_test().recv().unwrap();
        pane
    };
    let section = open(StreamOwner::Selection);
    let hosted = open(StreamOwner::HostedPane);
    let shown = store.snapshot();
    let repo = &shown.repos[0];
    let click = |pane: &PaneStore| {
        pane.navigate_blame(repo, BlameNavigation::Commit(CommitId("authoring".into())));
        store.barrier_for_test().recv().unwrap();
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .clone()
    };
    assert_eq!(click(&hosted), None);

    let mut stale = (*shown).clone();
    let id = section.binding.unwrap().view;
    Arc::make_mut(&mut stale.repos[0].diff_sessions)
        .get_mut(&id)
        .unwrap()
        .generation += 1;
    store.replace_snapshot_for_test(Arc::new(stale));
    assert_eq!(click(&section), None);

    store.replace_snapshot_for_test(shown.clone());
    assert_eq!(click(&section), Some(CommitId("authoring".into())));
}

#[gpui::test]
fn returning_to_a_live_stream_keeps_a_newer_blame_choice(cx: &mut gpui::TestAppContext) {
    let (view, cx) = long_file(cx, None, DiffViewMode::Split, true);
    let pane = diff_renderer(cx, &view);
    let saved = cx.update(|_, app| pane.read(app).capture_diff_viewport(app).unwrap());
    assert!(cx.debug_bounds("annotate_resize_handle").is_some());
    let button = cx.debug_bounds("diff_stream_section_blame_0").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("annotate_resize_handle").is_none());
    cx.update(|_, app| pane.update(app, |pane, cx| pane.restore_diff_viewport(saved, cx)));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("annotate_resize_handle").is_none());
}
