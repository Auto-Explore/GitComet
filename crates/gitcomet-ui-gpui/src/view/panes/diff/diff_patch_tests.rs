use crate::view::*;

#[gpui::test]
fn structural_context_menu_opens_without_installed_extensions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(crate::view::test_support::TestBackend));
    let (root, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        assert!(root.read(app).extension_window.is_none());
        root.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                pane.open_structural_menu(
                    Vec::new(),
                    Some("selected text".into()),
                    Vec::new(),
                    point(px(100.0), px(100.0)),
                    window,
                    cx,
                );
            });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(crate::view::test_support::popover_is_open(
            root.read(app),
            app
        ));
    });
}

#[gpui::test]
fn structural_unstage_explains_the_linked_worktree_restriction(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(crate::view::test_support::TestBackend));
    let (root, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let renderer = crate::view::test_support::diff_renderer(cx, &root);
    cx.update(|window, app| {
        renderer.update(app, |pane, cx| {
            pane.pending_target =
                Some(DiffTarget::working_tree("file.rs".into(), DiffArea::Staged));
            pane.store.set_linked(true);
            pane.open_structural_menu(
                vec![("line", Default::default())],
                Some("selected text".into()),
                Vec::new(),
                point(px(100.0), px(100.0)),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    let at = cx
        .debug_bounds("context_menu_unstage_line")
        .unwrap()
        .center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &root).as_deref(),
        Some("This preview is read-only. Open the linked worktree in its own tab to make changes.")
    );
    let copy = cx.debug_bounds("context_menu_copy").expect("Copy");
    cx.simulate_click(copy.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        let notices = root.read(app).toast_host.read(app).toasts_for_tests(app);
        assert_eq!(
            notices,
            [(
                crate::view::components::ToastKind::Success,
                "Selected text copied to clipboard".to_owned()
            )]
        );
    });
}
