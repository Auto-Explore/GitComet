//! What a diff row paints under its text: its tint, line-number
//! cells and changed-word fills, or the filler of a side with no line.

use super::*;

/// One frame's row surfaces.
fn draw_row_surfaces(cx: &mut gpui::VisualTestContext) -> Vec<rows::DiffRowSurfacePaint> {
    cx.update(|window, app| {
        rows::clear_diff_row_surface_log_for_tests();
        let _ = window.draw(app);
        rows::diff_row_surface_log_for_tests()
    })
}

fn surface(
    surfaces: &[rows::DiffRowSurfacePaint],
    visible_ix: usize,
    region: DiffTextRegion,
) -> rows::DiffRowSurfacePaint {
    *surfaces
        .iter()
        .find(|surface| surface.visible_ix == visible_ix && surface.region == region)
        .unwrap_or_else(|| panic!("no surface for row {visible_ix} {region:?}"))
}

/// The tint and line-number cells of a row in `set`, which has no edge bar.
fn tinted(
    theme: AppTheme,
    set: crate::theme::DiffColorSet,
) -> (Option<gpui::Rgba>, Option<gpui::Rgba>, Option<gpui::Rgba>) {
    let over_editor = |color| crate::theme::composite_over(theme.colors.editor.background, color);
    (
        Some(over_editor(set.background)),
        Some(over_editor(set.gutter_background)),
        None,
    )
}

/// A removed line, then an added one, each alone on its side of the split.
#[gpui::test]
fn a_row_marks_its_change_and_hatches_the_side_with_no_line(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(942),
        "row_surfaces",
        PathBuf::from("notes.txt"),
        "@@ -1,3 +1,3 @@\n keep\n-gone\n stay\n+fresh\n".to_string(),
        "keep\ngone\nstay\n".to_string(),
        "keep\nstay\nfresh\n".to_string(),
    );
    let theme = cx.update(|_window, app| view.read(app).diff_pane().read(app).theme);
    let plain = (Some(theme.colors.editor.background), None, None);
    let removed = tinted(theme, theme.colors.diff.removed);
    let added = tinted(theme, theme.colors.diff.added);
    let colors = |surface: rows::DiffRowSurfacePaint| (surface.bg, surface.gutter_bg, surface.bar);

    for layout in [DiffViewMode::Split, DiffViewMode::Inline] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.diff_pane()
                    .update(cx, |pane, cx| pane.set_diff_view_mode(layout, cx));
            });
        });
        wait_for_main_pane_condition(
            cx,
            &view,
            "a diff of four rows",
            |pane| {
                pane.file_diff_cache_target == Some(target.clone())
                    && pane.diff_view == layout
                    && pane.diff_visible_len() == 4
            },
            |pane| format!("rows={}", pane.diff_visible_len()),
        );
        let surfaces = draw_row_surfaces(cx);
        if layout == DiffViewMode::Inline {
            assert!(
                surfaces.iter().all(|surface| !surface.filler),
                "{surfaces:?}"
            );
            let row = |ix| colors(surface(&surfaces, ix, DiffTextRegion::Inline));
            assert_eq!(
                [row(0), row(1), row(2), row(3)],
                [plain, removed, plain, added]
            );
            continue;
        }
        let side = |ix, region| surface(&surfaces, ix, region);
        for context in [0, 2] {
            for region in [DiffTextRegion::SplitLeft, DiffTextRegion::SplitRight] {
                assert!(!side(context, region).filler);
                assert_eq!(colors(side(context, region)), plain);
            }
        }
        assert_eq!(colors(side(1, DiffTextRegion::SplitLeft)), removed);
        assert_eq!(colors(side(3, DiffTextRegion::SplitRight)), added);
        for (ix, region) in [
            (1, DiffTextRegion::SplitRight),
            (3, DiffTextRegion::SplitLeft),
        ] {
            assert!(side(ix, region).filler, "row {ix} {region:?}");
            assert_eq!(colors(side(ix, region)), (None, None, None));
            let record = draw_paint_record_for_visible_ix(cx, &view, ix, region);
            assert_eq!(record.text.as_ref(), "", "a filler draws no text");
        }
        // A line with no partner is tinted whole: no word is singled out.
        for (ix, region) in [
            (1, DiffTextRegion::SplitLeft),
            (3, DiffTextRegion::SplitRight),
        ] {
            let record = draw_paint_record_for_visible_ix(cx, &view, ix, region);
            assert_eq!(record.word_fills, [], "row {ix} {region:?}");
        }
    }
}

/// A row's fills are built once for its cached text and read on each
/// repaint; replacing that text builds them again.
#[gpui::test]
fn a_rows_word_fills_are_built_once_for_its_cached_text(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(943),
        "word_fill_cache",
        PathBuf::from("notes.txt"),
        "@@ -1 +1 @@\n-this is old text\n+this is new text\n".to_string(),
        "this is old text\n".to_string(),
        "this is new text\n".to_string(),
    );
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.set_diff_view_mode(DiffViewMode::Inline, cx)
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "an inline diff of one edited line",
        |pane| {
            pane.file_diff_cache_target == Some(target.clone())
                && pane.diff_view == DiffViewMode::Inline
                && pane.diff_visible_len() == 2
        },
        |pane| format!("rows={}", pane.diff_visible_len()),
    );
    // The first frame caches the text, the second the fills built for it.
    let painted = draw_paint_record_for_visible_ix(cx, &view, 0, DiffTextRegion::Inline);
    let painted_again = draw_paint_record_for_visible_ix(cx, &view, 0, DiffTextRegion::Inline);
    assert_eq!(painted.word_fills.len(), 1);
    assert_eq!(painted_again.word_fills, painted.word_fills);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, _cx| {
                let epoch = pane
                    .file_diff_style_cache_epochs
                    .inline_epoch(gitcomet_core::domain::DiffLineKind::Remove);
                let builds = std::cell::Cell::new(0);
                let fills = |pane: &mut DiffRenderer| {
                    pane.diff_row_word_fills(0, epoch, |_| {
                        builds.set(builds.get() + 1);
                        Vec::new()
                    })
                };
                let cached = fills(pane);
                assert_eq!(builds.get(), 0, "a repaint reads the cached fills");
                assert_eq!(
                    cached
                        .iter()
                        .map(|fill| (fill.range.clone(), fill.color))
                        .collect::<Vec<_>>(),
                    painted.word_fills
                );

                let text = pane
                    .diff_text_segments_cache_get(0, epoch)
                    .expect("the row's cached text")
                    .clone();
                pane.diff_text_segments_cache_set(0, epoch, text);
                assert!(fills(pane).is_empty());
                assert_eq!(builds.get(), 1, "new text builds its fills again");
            });
        });
    });
}
