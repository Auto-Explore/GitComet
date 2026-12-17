use super::{
    CheckState, DiffArea, GitCometView, PopoverKind, StashSeed, click_debug_selector, git,
    open_named_stash, refresh_and_draw, stash_store, wait_for_stash_control,
};
use crate::view::{DiffViewMode, rows};
use gitcomet_core::domain::DiffTarget;
use gpui::{px, size};
use std::fs;

#[gpui::test]
fn stash_dialog_is_at_least_as_large_as_activity_after_resizing(cx: &mut gpui::TestAppContext) {
    let (_dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.open_popover_centered(
                PopoverKind::HookActivity {
                    repo_id,
                    operation_id: None,
                },
                window,
                cx,
            );
        });
    });
    let windows = [(1280., 800.), (1920., 1080.), (2560., 1600.), (650., 580.)];
    let activity = windows.map(|(w, h)| {
        cx.simulate_resize(size(px(w), px(h)));
        refresh_and_draw(cx);
        cx.debug_bounds("hook_activity_panel").unwrap().size
    });
    click_debug_selector(cx, "hook_activity_close");
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    for ((w, h), minimum) in windows.into_iter().zip(activity) {
        cx.simulate_resize(size(px(w), px(h)));
        refresh_and_draw(cx);
        let panel = cx.debug_bounds("stash_panel").unwrap();
        assert!(
            panel.size.width >= minimum.width && panel.size.height >= minimum.height,
            "{w}×{h}: {panel:?} vs {minimum:?}"
        );
        assert!(panel.left() > px(0.) && panel.right() < px(w));
        assert!(panel.top() > px(0.) && panel.bottom() < px(h));
        for id in ["stash_close", "stash_go", "stash_patch_7"] {
            assert!(
                panel.contains(&cx.debug_bounds(id).unwrap().center()),
                "{id}"
            );
        }
    }
}

#[gpui::test]
fn stash_uses_one_column_for_additions_and_deletions_and_restores_split(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let text: String = (0..100).map(|ix| format!("line {ix}\n")).collect();
    fs::write(root.join("0.txt"), &text).unwrap();
    git(root, &["add", "0.txt"]);
    git(root, &["commit", "-qm", "base", "--", "0.txt"]);
    fs::remove_file(root.join("0.txt")).unwrap();
    fs::write(root.join("new.txt"), &text).unwrap();
    git(root, &["add", "new.txt"]);
    // The same path is a modified file on its unstaged side.
    fs::write(root.join("new.txt"), format!("{text}another line\n")).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_view_mode(DiffViewMode::Split, cx)
        })
    });
    open_named_stash(&view, cx, StashSeed::All);
    for (selector, path, area) in [
        ("stash_file_0", "0.txt", DiffArea::Unstaged),
        ("stash_file_4", "new.txt", DiffArea::Staged),
    ] {
        click_debug_selector(cx, selector);
        wait_for_stash_control(cx, "stash_patch_7");
        let renderer = cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.stash_preview_renderer().unwrap().clone()
        });
        if area == DiffArea::Staged {
            cx.update(|_, app| renderer.update(app, |pane, cx| pane.set_diff_word_wrap(true, cx)));
            refresh_and_draw(cx);
        }
        cx.update(|window, app| {
            let scale = crate::ui_scale::UiScale::current(app);
            let font = crate::font_preferences::current_editor_font_family(app);
            let pane = renderer.read(app);
            let target = DiffTarget::working_tree(path.into(), area);
            assert_eq!(pane.rendered_diff_target(), Some(&target));
            assert_eq!(pane.diff_view, DiffViewMode::Inline);
            assert!(pane.is_file_diff_view_active());
            assert_eq!(pane.diff_visible_len(), 100, "no patch metadata for {path}");
            let viewport = pane.diff_scroll.0.borrow().base_handle.bounds();
            assert!(viewport.size.width > pane.measured_content_width.unwrap() * 0.9);
            let text = pane
                .diff_text_hitboxes
                .values()
                .find(|hit| hit.painted_text.as_ref() == "line 3")
                .expect("visible line");
            let inset = text.bounds.left() - viewport.left() - pane.hosted_gutter_width(scale);
            let one_number = rows::diff_canvas_single_column_text_start(scale);
            assert!(
                (inset - one_number).abs() <= px(1.),
                "{path}: {inset:?} vs {one_number:?}"
            );
            if area == DiffArea::Staged {
                let cell = rows::diff_canvas_text_wrap_char_width(
                    window,
                    font,
                    pane.theme.metrics.editor_font_size_px,
                )
                .max(px(1.));
                let painted_columns =
                    (f32::from(text.bounds.size.width) / f32::from(cell)).floor() as usize;
                let wrapped_columns = pane.diff_wrap_visible_cache_key.unwrap().inline_columns;
                assert!(
                    painted_columns.abs_diff(wrapped_columns) <= 1,
                    "{painted_columns} vs {wrapped_columns}"
                );
            }
            assert!(pane.diff_scrollbar_markers_cache.is_empty());
            assert!(pane.compute_diff_scrollbar_markers().is_empty());
            // The margin already marks the file. The patch should leave the text
            // as readable as the main viewer's whole-file preview.
            assert!(
                pane.diff_word_highlights
                    .iter()
                    .flatten()
                    .all(Vec::is_empty)
            );
        });
        assert!(cx.debug_bounds("diff_view_toggle").is_none());
        click_debug_selector(cx, "stash_patch_7");
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            assert_eq!(host.stash_area_state(path, area), CheckState::Mixed);
        });
    }
    click_debug_selector(cx, "stash_file_2");
    wait_for_stash_control(cx, "diff_view_toggle");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let pane = host.stash_preview_renderer().unwrap().read(app);
        assert_eq!(pane.diff_view, DiffViewMode::Split);
    });
}
