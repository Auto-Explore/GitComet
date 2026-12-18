use super::*;

fn open_details_menu(
    root: &mut GitCometView,
    window: &mut Window,
    cx: &mut gpui::Context<GitCometView>,
) {
    root.details_pane.update(cx, |pane, cx| {
        pane.open_popover_at(
            PopoverKind::AddRepoMenu,
            point(px(31.), px(47.)),
            window,
            cx,
        );
    });
    assert!(
        root.popover_host.read(cx).popover.is_none(),
        "must leave the root update before opening the menu"
    );
}

#[gpui::test]
fn nested_requests_keep_point_and_bounds_anchors(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| view.update(app, |root, cx| open_details_menu(root, window, cx)));
    cx.run_until_parked();
    let bounds = Bounds::new(point(px(75.), px(43.)), gpui::size(px(44.), px(35.)));
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            assert!(matches!(root.popover_host.read(cx).popover_anchor,
                Some(PopoverAnchor::Point(p)) if p == point(px(31.),px(47.))));
            let history = root.main_pane.read(cx).history_view.clone();
            history.update(cx, |pane, cx| {
                pane.open_popover_for_bounds(PopoverKind::AddRepoMenu, bounds, window, cx);
            });
            assert!(matches!(
                root.popover_host.read(cx).popover_anchor,
                Some(PopoverAnchor::Point(_))
            ));
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(
            matches!(view.read(app).popover_host.read(app).popover_anchor,
            Some(PopoverAnchor::Bounds(b)) if b == bounds)
        );
    });
}

#[gpui::test]
fn deferred_popover_ignores_a_replaced_root_even_when_retained(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (old, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let replacement = cx.update(|window, app| {
        old.update(app, |root, cx| open_details_menu(root, window, cx));
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        window.replace_root(app, |window, cx| {
            GitCometView::new(store, events, None, window, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        for view in [&old, &replacement] {
            assert!(view.read(app).popover_host.read(app).popover.is_none());
        }
    });
}

#[gpui::test]
fn deferred_popover_ignores_a_closed_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
    let retained = handle
        .update(cx, |root, window, cx| {
            open_details_menu(root, window, cx);
            window.remove_window();
            cx.entity()
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| assert!(retained.read(app).popover_host.read(app).popover.is_none()));
}
