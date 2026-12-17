use super::{
    DiffArea, GitCometView, StashSeed, click_debug_selector, git, open_named_stash, stash_store,
    wait_for_stash_close, wait_for_stash_control,
};
use gitcomet_core::domain::DiffTarget;
use gpui::{Entity, VisualTestContext};
use std::fs;

fn png(red: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(32, 32, image::Rgba([red, 0, 0, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn assert_image(
    view: &Entity<GitCometView>,
    cx: &mut VisualTestContext,
    target: DiffTarget,
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) {
    wait_for_stash_control(cx, "image_viewport");
    let layout = if old.is_some() && new.is_some() {
        "diff_image_container"
    } else {
        "diff_image_single"
    };
    assert!(cx.debug_bounds(layout).is_some());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let pane = host.stash_preview_renderer().unwrap().read(app);
        assert_eq!(pane.rendered_diff_target(), Some(&target));
        let image = pane
            .rendered_file_image_diff_loadable()
            .unwrap()
            .ready()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(image.old.as_deref(), old);
        assert_eq!(image.new.as_deref(), new);
    });
}

#[gpui::test]
fn staged_and_unstaged_images_compare_the_selected_versions(cx: &mut gpui::TestAppContext) {
    let _cached_views = crate::view::enable_stable_cached_views_for_test();
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let path = "0.png";
    let (head, index, working) = (png(0), png(100), png(200));
    fs::write(root.join(path), &head).unwrap();
    git(root, &["add", path]);
    git(root, &["commit", "-qm", "image", "--", path]);
    fs::write(root.join(path), &index).unwrap();
    git(root, &["add", path]);
    fs::write(root.join(path), &working).unwrap();

    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    assert_image(
        &view,
        cx,
        DiffTarget::working_tree(path.into(), DiffArea::Unstaged),
        Some(&index),
        Some(&working),
    );
    click_debug_selector(cx, "stash_file_3");
    assert_image(
        &view,
        cx,
        DiffTarget::working_tree(path.into(), DiffArea::Staged),
        Some(&head),
        Some(&index),
    );
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(root, &["show", "stash@{0}^2:0.png"]), index);
    assert_eq!(git(root, &["show", "stash@{0}:0.png"]), working);
    assert_eq!(fs::read(root.join(path)).unwrap(), head);
}

#[gpui::test]
fn untracked_image_uses_the_single_image_viewer(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let image = png(255);
    fs::write(dir.path().join("0.png"), &image).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Unstaged,
            paths: vec!["0.png".into()].into(),
        },
    );
    click_debug_selector(cx, "stash_file_0");
    assert_image(
        &view,
        cx,
        DiffTarget::working_tree("0.png".into(), DiffArea::Unstaged),
        None,
        Some(&image),
    );
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(dir.path(), &["show", "stash@{0}^3:0.png"]), image);
    assert!(!dir.path().join("0.png").exists());
    assert!(dir.path().join("new.txt").exists());
}

#[gpui::test]
fn deleted_extensionless_picture_uses_the_old_side(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let image = png(255);
    // Both the workspace and the UI crate have an unrelated assets/ directory.
    // The preview must resolve this name in the test repository alone.
    fs::write(root.join("assets"), &image).unwrap();
    git(root, &["add", "assets"]);
    git(root, &["commit", "-qm", "image", "--", "assets"]);
    fs::remove_file(root.join("assets")).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_1");
    assert_image(
        &view,
        cx,
        DiffTarget::working_tree("assets".into(), DiffArea::Unstaged),
        Some(&image),
        None,
    );
}

#[gpui::test]
fn svg_code_keeps_the_stash_line_controls(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffViewMode;

    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let svg = |color| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="{color}"/></svg>
"#
        )
    };
    fs::write(root.join("0.svg"), svg("red")).unwrap();
    git(root, &["add", "0.svg"]);
    git(root, &["commit", "-qm", "image", "--", "0.svg"]);
    fs::write(root.join("0.svg"), svg("blue")).unwrap();
    fs::write(root.join("1.svg"), svg("green")).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_view_mode(DiffViewMode::Split, cx)
        });
    });
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_1");
    wait_for_stash_control(cx, "diff_image_single");
    click_debug_selector(cx, "svg_diff_view_code");
    super::refresh_and_draw(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let pane = host.stash_preview_renderer().unwrap().read(app);
        assert_eq!(pane.diff_view, DiffViewMode::Inline);
    });
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "diff_image_container");
    click_debug_selector(cx, "svg_diff_view_code");
    wait_for_stash_control(cx, "stash_patch_5");
    click_debug_selector(cx, "stash_patch_5");
    click_debug_selector(cx, "svg_diff_view_image");
    wait_for_stash_control(cx, "diff_image_container");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let pane = host.stash_preview_renderer().unwrap().read(app);
        assert_eq!(pane.diff_view, DiffViewMode::Split);
        assert_eq!(host.stash_file_state("0.svg"), super::CheckState::Mixed);
    });
}

#[gpui::test]
fn extensionless_text_keeps_its_patch_and_unknown_binary_is_not_an_image(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    fs::write(root.join("0"), "BM text\n").unwrap();
    fs::write(root.join("1"), b"\x00\xff\xfe\xff").unwrap();
    git(root, &["add", "0", "1"]);
    git(
        root,
        &["commit", "-qm", "extensionless files", "--", "0", "1"],
    );
    fs::write(root.join("0"), "BM changed\n").unwrap();
    fs::write(root.join("1"), b"\0\0\x01\0\xff\xfe\xffbinary data").unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_5");
    click_debug_selector(cx, "stash_file_1");
    super::wait_until("whole-file binary preview", || {
        cx.run_until_parked();
        super::refresh_and_draw(cx);
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.stash_preview_renderer().is_some_and(|renderer| {
                let pane = renderer.read(app);
                matches!(
                    pane.file_diff_cache_error,
                    Some(crate::view::panes::diff::diff_cache::FileDiffCacheError::NotText { .. })
                )
            })
        })
    });
    assert!(cx.debug_bounds("image_viewport").is_none());
}
