use super::*;
use crate::view::panels::tests::diff_renderer;

fn open_mergetool_settings_and_draw(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::MergetoolSettingsMenu,
                    gpui::point(gpui::px(320.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

fn click_debug_selector(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

/// Whether the entry of the open menu's model carries a check mark.
fn is_checked(view: &gpui::Entity<GitCometView>, name: &str, app: &mut gpui::App) -> bool {
    let host = view.read(app).popover_host.clone();
    let model = host
        .update(app, |host, cx| {
            host.context_menu_model(&PopoverKind::MergetoolSettingsMenu, cx)
        })
        .expect("merge tool settings model");
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry { label, icon, .. } if label.as_ref() == name => {
                Some(icon.is_some())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the merge tool cog lists {name}"))
}

/// The menu stays open, so several options can be switched in one visit.
#[gpui::test]
fn view_options_switch_both_ways_from_the_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    open_mergetool_settings_and_draw(&view, cx);
    let renderer = diff_renderer(cx, &view);

    let auto_advance = "Auto-advance to next unresolved after pick";
    let line_numbers = "Show line numbers";
    let preferences =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, app| renderer.read(app).merge_tool);
    let before = preferences(cx);
    for name in [auto_advance, line_numbers] {
        let selector: &'static str =
            super::context_menu::context_menu_entry_debug_selector(name).leak();
        for _ in 0..2 {
            let was_checked = cx.update(|_, app| is_checked(&view, name, app));
            click_debug_selector(cx, selector);
            cx.update(|window, app| {
                let _ = window.draw(app);
                assert_eq!(is_checked(&view, name, app), !was_checked, "{name}");
                assert!(view.read(app).popover_host.read(app).is_open());
            });
            let mut expected = before;
            if name == auto_advance {
                expected.auto_advance = !was_checked;
            } else {
                expected.show_line_numbers = !was_checked;
            }
            assert_eq!(
                preferences(cx),
                expected,
                "{name} reaches the merge tool and leaves the other option alone"
            );
        }
    }
}

#[gpui::test]
fn italic_comments_entry_follows_and_sets_the_shared_appearance(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    open_mergetool_settings_and_draw(&view, cx);
    let selector: &'static str =
        super::context_menu::context_menu_entry_debug_selector("Render comments as italic").leak();

    for enabled in [true, false] {
        click_debug_selector(cx, selector);
        cx.update(|window, app| {
            let _ = window.draw(app);
            crate::view::test_support::assert_italic_comments(view.read(app), app, enabled);
            assert!(view.read(app).popover_host.read(app).is_open());
            assert_eq!(is_checked(&view, "Render comments as italic", app), enabled);
        });
    }
}
