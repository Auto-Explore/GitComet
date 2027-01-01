//! Hiding sidebar sections: the header's menu button, what a hidden section
//! leaves behind, and the change reaching every window.

use super::section_preferences::publish_sidebar_preferences;
use super::*;
use crate::view::preferences::SidebarPreferences;
use crate::view::test_support::{self, TestBackend};

/// A repository with three stashes, shown in an expanded sidebar.
fn open_sidebar(
    cx: &mut gpui::TestAppContext,
) -> (
    AppStore,
    Entity<GitCometView>,
    Entity<SidebarPaneView>,
    &mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.replace_snapshot_for_test(long_list_tests::fixture(
        3,
        CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
    ));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::sync_store_snapshot(view, cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    (store, view, pane, cx)
}

/// The row of the header with `key`, and how many stash rows the list has.
fn section(
    cx: &mut gpui::VisualTestContext,
    pane: &Entity<SidebarPaneView>,
    key: &str,
) -> (Option<usize>, usize) {
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            (
                presentation.structure.headers.get(key).copied(),
                presentation
                    .rows
                    .iter()
                    .filter(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
                    .count(),
            )
        })
    })
}

fn bounds(cx: &mut gpui::VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.leak())
}

#[gpui::test]
fn a_section_headers_menu_button_opens_its_menu_and_moves_nothing(cx: &mut gpui::TestAppContext) {
    let (_store, view, pane, cx) = open_sidebar(cx);
    let stash_key = branch_sidebar::stash_section_storage_key();
    let (ix, stashes) = section(cx, &pane, stash_key);
    let ix = ix.expect("the Stashes header");
    assert_eq!(stashes, 3);

    let header = bounds(cx, format!("sidebar_sticky_header_{ix}")).expect("header");
    let title = bounds(cx, format!("sidebar_section_title_{ix}")).expect("title");
    let count = bounds(cx, format!("sidebar_section_count_{ix}")).expect("count");
    let actions = bounds(cx, format!("sidebar_section_{ix}_actions")).expect("menu button");
    assert!(
        actions.left() >= count.right(),
        "the button ends the header"
    );
    assert!(actions.right() <= header.right());
    assert!(actions.top() >= header.top() && actions.bottom() <= header.bottom());

    let at = actions.center();
    let modifiers = gpui::Modifiers::default();
    cx.simulate_mouse_move(at, None, modifiers);
    test_support::redraw(cx);
    let placed = |cx: &mut gpui::VisualTestContext| {
        (
            bounds(cx, format!("sidebar_section_title_{ix}")),
            bounds(cx, format!("sidebar_section_count_{ix}")),
            bounds(cx, format!("sidebar_section_{ix}_actions")),
        )
    };
    assert_eq!(
        placed(cx),
        (Some(title), Some(count), Some(actions)),
        "the pointer on the header moves nothing"
    );

    cx.simulate_mouse_down(at, gpui::MouseButton::Left, modifiers);
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, modifiers);
    cx.run_until_parked();
    test_support::redraw(cx);
    let repo_id = cx.update(|_, app| pane.read(app).active_repo_id().unwrap());
    assert_eq!(
        cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
        Some(PopoverKind::StashSectionMenu { repo_id }),
        "the button opens the menu a right-click on the header opens"
    );
    assert_eq!(
        section(cx, &pane, stash_key),
        (Some(ix), 3),
        "and does not fold the section"
    );
    assert_eq!(placed(cx), (Some(title), Some(count), Some(actions)));
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app).active_context_menu_invoker.as_deref(),
            Some(format!("stash_section_menu_{}", repo_id.0).as_str()),
            "the header draws as open, which keeps the button shown"
        );
    });
}

#[gpui::test]
fn every_section_header_has_the_menu_button(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_sidebar(cx);
    let (headers, available) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let headers = pane
                .branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .sections
                .clone();
            let available = SidebarSection::DEFAULT_ORDER
                .into_iter()
                .filter(|section| section.is_available(pane.active_repo()))
                .count();
            (headers, available)
        })
    });
    assert!(available >= 6, "the sections every repository has");
    assert_eq!(headers.len(), available);
    for ix in headers {
        // Scroll each header into view: only painted rows have bounds.
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.branches_scroll
                    .scroll_to_item_strict(ix, gpui::ScrollStrategy::Top);
                cx.notify();
            })
        });
        test_support::redraw(cx);
        test_support::redraw(cx);
        assert!(
            bounds(cx, format!("sidebar_section_{ix}_actions")).is_some(),
            "header {ix}"
        );
    }
}

#[gpui::test]
fn a_hidden_section_has_no_rows_no_rail_icon_and_asks_for_nothing(cx: &mut gpui::TestAppContext) {
    let (store, view, pane, cx) = open_sidebar(cx);
    let stash_key = branch_sidebar::stash_section_storage_key();
    let tags_key = branch_sidebar::tags_section_storage_key();
    repository_preferences_tests::wait_for_sidebar_request(&store, &|request| {
        request.stashes && request.tags
    });
    let (ix, _) = section(cx, &pane, stash_key);
    let ix = ix.unwrap();
    assert!(bounds(cx, format!("stash_section_{ix}")).is_some());

    cx.update(|_, app| pane.update(app, |pane, cx| pane.hide_section(stash_key, cx)));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(section(cx, &pane, stash_key), (None, 0));
    assert!(
        bounds(cx, format!("stash_section_{ix}")).is_none(),
        "no header is painted where it was"
    );
    assert!(section(cx, &pane, tags_key).0.is_some());
    let request =
        repository_preferences_tests::wait_for_sidebar_request(&store, &|request| !request.stashes);
    assert!(request.worktrees && request.tags, "{request:?}");

    // A search neither shows the hidden section's rows nor loads them.
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.set_extension_branch_search("stash".into(), Default::default(), cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(section(cx, &pane, stash_key), (None, 0));
    assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.set_extension_branch_search("".into(), Default::default(), cx)
        })
    });

    // The minimized rail does not offer it either.
    cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(true, cx)));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("collapsed_sidebar_icon_tags").is_some());
    assert!(cx.debug_bounds("collapsed_sidebar_icon_stashes").is_none());
    assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
}

#[gpui::test]
fn hiding_the_section_a_rail_flyout_shows_closes_the_flyout(cx: &mut gpui::TestAppContext) {
    let (store, view, pane, cx) = open_sidebar(cx);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
                cx,
            );
        })
    });
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("collapsed_popover_section_menu").is_some(),
        "the flyout has the section's menu, which holds Hide Stashes"
    );
    test_support::drain_store_worker(&view, cx);
    assert!(store.snapshot().repos[0].sidebar_data_request.stashes);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.hide_section(branch_sidebar::stash_section_storage_key(), cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(view.read(app).sidebar_collapsed_popover, None);
    });
    test_support::drain_store_worker(&view, cx);
    assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
}

#[gpui::test]
fn a_hidden_section_is_hidden_in_every_window(cx: &mut gpui::TestAppContext) {
    let (other_store, other_events) = AppStore::new_test(Arc::new(TestBackend));
    other_store.replace_snapshot_for_test(long_list_tests::fixture(
        2,
        CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
    ));
    let other = cx.add_window(|window, cx| {
        GitCometView::new(other_store.clone(), other_events, None, window, cx)
    });
    let (_store, _view, pane, cx) = open_sidebar(cx);
    let stash_key = branch_sidebar::stash_section_storage_key();
    // Whether the other window's list has the Stashes section, and its set.
    let other_window = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            other
                .update(app, |view, _, cx| {
                    test_support::sync_store_snapshot(view, cx);
                    view.sidebar_pane.update(cx, |pane, _| {
                        (
                            pane.branch_sidebar_presentation_cached()
                                .unwrap()
                                .structure
                                .headers
                                .contains_key(stash_key),
                            (**pane.hidden_sections()).clone(),
                        )
                    })
                })
                .unwrap()
        })
    };
    assert_eq!(other_window(cx), (true, BTreeSet::new()));

    cx.update(|_, app| pane.update(app, |pane, cx| pane.hide_section(stash_key, cx)));
    cx.run_until_parked();
    assert_eq!(section(cx, &pane, stash_key), (None, 0));
    assert_eq!(
        other_window(cx),
        (false, BTreeSet::from([stash_key.to_string()]))
    );

    // Showing it again, as Settings does, reaches both windows too.
    cx.update(|_, app| publish_sidebar_preferences(SidebarPreferences::default(), app));
    cx.run_until_parked();
    assert_eq!(section(cx, &pane, stash_key).1, 3);
    assert_eq!(other_window(cx), (true, BTreeSet::new()));
}

#[gpui::test]
fn with_every_section_hidden_the_sidebar_shows_the_way_back(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_sidebar(cx);
    let every: BTreeSet<String> = SidebarSection::DEFAULT_ORDER
        .into_iter()
        .map(SidebarSection::hideable)
        .map(|section| section.key.to_string())
        .collect();
    assert_eq!(every.len(), 8, "git-annex included");
    cx.update(|_, app| publish_sidebar_preferences(SidebarPreferences::hiding(every), app));
    cx.run_until_parked();
    test_support::redraw(cx);
    let rows = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .to_vec()
        })
    });
    assert_eq!(rows, [BranchSidebarRow::AllSectionsHidden]);
    // The card is the list's first row, which the list measures: it is
    // still laid out two lines tall.
    let row_height = cx.update(|_, app| {
        crate::view::rows::sidebar::sidebar_list_row_height(
            AppTheme::current(app),
            crate::ui_scale::current(app).percent,
        )
    });
    let card = cx.debug_bounds("all_sections_hidden_card_0").unwrap();
    assert_eq!(card.size.height, row_height * 2.0);
    assert_eq!(
        cx.update(|_, app| pane.read(app).branch_list_content_height_for_test()),
        Some(row_height * 2.0)
    );
    assert!(
        cx.debug_bounds("all_sections_hidden_settings_0").is_some(),
        "the card offers Settings"
    );
    assert!(
        cx.debug_bounds("collapsed_sidebar_icon_files").is_none(),
        "the sidebar is expanded"
    );
}
