use super::*;
use crate::view::test_support::{self, TestBackend};

fn scroll(cx: &mut gpui::VisualTestContext, position: Point<Pixels>, delta: Point<Pixels>) {
    cx.simulate_event(gpui::ScrollWheelEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(delta),
        modifiers: Default::default(),
        touch_phase: gpui::TouchPhase::Moved,
    });
}

fn fixture(count: usize) -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(count);
    let state_mut = Arc::make_mut(&mut state);
    state_mut.repos[0].head_branch = Loadable::Ready("shared/topic-000000".into());
    state
}

fn insert_branch(state: &mut Arc<AppState>, name: &str) {
    let repo = &mut Arc::make_mut(state).repos[0];
    if let Loadable::Ready(branches) = &mut repo.branches {
        let mut branch = branches[0].clone();
        branch.name = name.into();
        Arc::make_mut(branches).push(branch);
    }
    repo.branches_rev += 1;
}

/// The Local Branches header's row: Worktrees comes before it.
fn local_header_ix(
    pane: &gpui::Entity<SidebarPaneView>,
    cx: &mut gpui::VisualTestContext,
) -> usize {
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers[branch_sidebar::local_section_storage_key()]
        })
    })
}

fn ancestor_menu(
    pane: &gpui::Entity<SidebarPaneView>,
    cx: &mut gpui::VisualTestContext,
) -> &'static str {
    let ix = local_header_ix(pane, cx);
    format!("sidebar_ancestor_menu_{ix}").leak()
}

fn selector(ix: usize) -> &'static str {
    format!("sidebar_sticky_header_{ix}").leak()
}

#[gpui::test]
fn review_selected_pin_falls_back_to_tree_when_its_copy_disappears(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(10);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    for removal in ["unpin", "collapse", "filter"] {
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                let target = BranchMenuTarget::local("shared/topic-000001");
                pane.sidebar_pinned_branches_by_repo.insert(
                    state.repos[0].spec.workdir.clone(),
                    BTreeSet::from(["group:local:shared".into()]),
                );
                pane.set_collapsed_keys_for_test(&[]);
                pane.branch_filter_query.clear();
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let ix = presentation
                    .pins
                    .iter()
                    .position(|row| {
                        matches!(
                            row, BranchSidebarRow::Branch { target: t, .. } if *t == target
                        )
                    })
                    .unwrap();
                pane.set_selected_branch(
                    state.repos[0].id,
                    target.clone(),
                    Some(presentation.row_keys[ix].clone()),
                    cx,
                );
                assert!(pane.selected_branch_for_row(None).is_none());
                match removal {
                    "unpin" => {
                        pane.toggle_sidebar_pin(state.repos[0].id, "group:local:shared".into(), cx)
                    }
                    "collapse" => pane.set_collapsed_keys_for_test(&["group:local:shared"]),
                    _ => pane.branch_filter_query = "no matching branches".into(),
                }
                pane.branch_sidebar_presentation_cached().unwrap();
                assert!(
                    pane.selected_branch_pin_key.is_none(),
                    "stale copy after {removal}"
                );
                assert_eq!(pane.selected_branch_for_row(None).unwrap().target, target);

                pane.set_collapsed_keys_for_test(&[]);
                pane.branch_filter_query.clear();
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let ix = presentation
                    .rows
                    .iter()
                    .rposition(|row| {
                        matches!(
                            row, BranchSidebarRow::Branch { target: t, .. } if *t == target
                        )
                    })
                    .unwrap();
                assert!(
                    pane.sticky_context
                        .as_ref()
                        .unwrap()
                        .eligible_rows
                        .contains(&ix),
                    "restored tree selection after {removal}"
                );
            })
        });
    }
}

#[gpui::test]
fn review_rail_popovers_preserve_expanded_tree_scroll(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let state = fixture(1_000);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branches_scroll
                .scroll_to_item_strict(500, gpui::ScrollStrategy::Top);
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let before = cx.update(|_, app| {
        pane.read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .offset()
    });
    assert!(before.y < px(-1_000.0));
    for section in [
        CollapsedSidebarSection::Builtin(SidebarSection::Local),
        CollapsedSidebarSection::Builtin(SidebarSection::Remote),
    ] {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(section, cx);
            })
        });
        test_support::redraw(cx);
    }
    cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(false, cx)));
    test_support::redraw(cx);
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app)
                .branches_scroll
                .0
                .borrow()
                .base_handle
                .offset(),
            before
        )
    });

    // A repository switch must reset the parked tree as well as the popover.
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Local),
                cx,
            );
        })
    });
    test_support::redraw(cx);
    let mut next = fixture(1_000);
    let next_state = Arc::make_mut(&mut next);
    next_state.repos[0].id = RepoId(82);
    next_state.active_repo = Some(RepoId(82));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(next.clone());
            test_support::push_test_state(view, next, cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(false, cx)));
    test_support::redraw(cx);
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app)
                .branches_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y,
            px(0.0)
        )
    });
}

#[gpui::test]
fn review_rail_group_rows_use_the_popover_surface(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let state = fixture(4);
    let theme = AppTheme::from_key("sunset_veil").unwrap();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
            view.set_theme(theme, cx);
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Local),
                cx,
            );
        })
    });
    test_support::redraw(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    test_support::redraw(cx);
    let fills = crate::test_support::painted_control_quads(cx, "branch_group_0");
    // Rail rows inherit the popover's raised surface. Compare RGB independently
    // of the opening animation's opacity so a faint chrome band also fails.
    assert!(
        !fills.iter().any(|(fill, _)| {
            let Some(mut color) = fill.as_solid() else {
                return false;
            };
            color.alpha = 1.0;
            gpui::Background::from(color) == theme.colors.sidebar.background.into()
        }),
        "expanded-tree bands were painted in the rail: {fills:?}"
    );
}

#[gpui::test]
fn sticky_sidebar_headers_scroll_navigate_and_respect_group_collapse(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(1_000);
    Arc::make_mut(&mut state).repos[0].worktrees = long_list_tests::fixture(
        40,
        CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
    )
    .repos[0]
        .worktrees
        .clone();
    Arc::make_mut(&mut state).repos[0].stashes = long_list_tests::fixture(
        100,
        CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
    )
    .repos[0]
        .stashes
        .clone();
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    let (headers, worktrees, stashes, group, rows) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            assert_eq!(presentation.structure.sections.len(), 6);
            let group = presentation.structure.headers
                [branch_sidebar::local_group_storage_key("shared").as_str()];
            assert!(
                pane.sticky_context
                    .as_ref()
                    .unwrap()
                    .eligible_rows
                    .contains(&group)
            );
            (
                pane.sticky_context.as_ref().unwrap().eligible_rows.clone(),
                presentation.structure.headers
                    [branch_sidebar::SidebarSection::Worktrees.storage_key()],
                presentation.structure.headers[branch_sidebar::stash_section_storage_key()],
                group,
                presentation.rows.clone(),
            )
        })
    });
    let mut bottom = px(0.0);
    for ix in headers.iter() {
        let bounds = cx
            .debug_bounds(selector(*ix))
            .expect("every eligible header is painted");
        assert!(bounds.top() >= bottom);
        bottom = bounds.bottom();
    }
    // Wheel input over a sticky header must reach the one main scroll surface.
    let local = cx.debug_bounds(selector(0)).unwrap();
    scroll(cx, local.center(), point(px(0.0), px(-800.0)));
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert!(pane.branches_scroll.0.borrow().base_handle.offset().y < px(0.0));
            assert!(Rc::ptr_eq(
                &rows,
                &pane.branch_sidebar_presentation_cached().unwrap().rows
            ));
        })
    });
    let stash = cx.debug_bounds(selector(stashes)).unwrap();
    cx.simulate_click(stash.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    let after_stash = cx.update(|_, app| {
        pane.read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .y
    });
    assert!(after_stash < px(-20_000.0));
    let worktree = cx.debug_bounds(selector(worktrees)).unwrap();
    cx.simulate_click(worktree.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(
        cx.update(|_, app| pane
            .read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .y)
            > after_stash
    );
    // The clicked heading keeps focus as it moves. Stuck away from its rows,
    // Enter uses the same offset-aware navigation as a pointer click.
    let worktree_offset = cx.update(|_, app| {
        pane.read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .offset()
    });
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branches_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-2_000.0)));
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let press_enter = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        test_support::redraw(cx);
        test_support::redraw(cx);
    };
    let row_count = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .rows
                    .len()
            })
        })
    };
    press_enter(cx);
    assert_eq!(
        cx.update(|_, app| pane
            .read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .offset()),
        worktree_offset
    );
    assert_eq!(row_count(cx), rows.len(), "a stuck header folds nothing");
    // Where its section starts, Enter folds the section, and unfolds it again.
    press_enter(cx);
    assert_eq!(
        row_count(cx),
        rows.len() - 41,
        "the forty worktrees fold away"
    );
    press_enter(cx);
    assert_eq!(row_count(cx), rows.len());
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.navigate_sidebar_header(
                branch_sidebar::local_group_storage_key("shared").into(),
                cx,
            );
        })
    });
    test_support::redraw(cx);
    let toggle = cx
        .debug_bounds(format!("sidebar_group_toggle_{group}").leak())
        .unwrap();
    cx.simulate_click(toggle.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            let group = presentation.structure.headers
                [branch_sidebar::local_group_storage_key("shared").as_str()];
            assert!(
                !pane
                    .sticky_context
                    .as_ref()
                    .unwrap()
                    .eligible_rows
                    .contains(&group)
            );
            assert!(branch_sidebar::is_collapsed(
                &pane.collapsed_items_for_test(),
                &branch_sidebar::local_group_storage_key("shared")
            ));
        })
    });
}

#[gpui::test]
fn sticky_sidebar_section_gaps_close_when_headers_stick(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(1_000);
    Arc::make_mut(&mut state).repos[0].worktrees = long_list_tests::fixture(
        40,
        CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
    )
    .repos[0]
        .worktrees
        .clone();
    Arc::make_mut(&mut state).repos[0].stashes = long_list_tests::fixture(
        100,
        CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
    )
    .repos[0]
        .stashes
        .clone();
    // The last section needs content below its header to scroll to the top.
    Arc::make_mut(&mut state).repos[0].tags = Loadable::Ready(Arc::new(
        (0..100)
            .map(|i| Tag {
                name: format!("v{i}"),
                target: CommitId("a".into()),
                created: None,
            })
            .collect(),
    ));
    let repo_id = state.repos[0].id.0;
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    test_support::redraw(cx);
    let (rows, sections, remote, tops) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            (
                p.rows.clone(),
                p.structure.sections.clone(),
                p.structure.headers[branch_sidebar::remote_section_storage_key()],
                pane.sidebar_row_tops_for_test(),
            )
        })
    });
    let row_height = px(tops.line());
    assert_eq!(sections.len(), 6);
    for section in &sections[1..] {
        assert!(matches!(rows[section - 1], BranchSidebarRow::SectionSpacer));
    }
    let set_offset = |cx: &mut gpui::VisualTestContext, offset: Pixels| {
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.branches_scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.0), -offset));
                cx.notify();
            })
        });
        test_support::redraw(cx);
    };
    // Overlay rows in stack order: (row, painted bounds, natural top).
    let sticky = |cx: &mut gpui::VisualTestContext| {
        let (decorated, natural) = cx.update(|_, app| {
            let pane = pane.read(app);
            let handle = pane.branches_scroll.0.borrow();
            (
                pane.decorated_sidebar_rows(),
                handle.base_handle.bounds().top() + handle.base_handle.offset().y,
            )
        });
        let mut painted = Vec::new();
        for ix in decorated.iter().copied() {
            let bounds = cx.debug_bounds(selector(ix)).unwrap();
            painted.push((ix, bounds, natural + px(tops.top(ix))));
        }
        painted
    };
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
    // A gap slot slides under the edge stacks: stuck neighbours always touch.
    let assert_stacks_touch = |painted: &[(usize, Bounds<Pixels>, Pixels)]| {
        for pair in painted.windows(2) {
            let (a, above, above_natural) = pair[0];
            let (b, below, below_natural) = pair[1];
            if below.top() > below_natural + px(0.5) || above.top() < above_natural - px(0.5) {
                assert!(near(below.top(), above.bottom()), "gap between {a} and {b}");
            }
        }
    };

    // At the top, every later section waits in the bottom stack.
    let painted = sticky(cx);
    assert_stacks_touch(&painted);
    for (ix, bounds, natural) in &painted {
        if sections[1..].contains(ix) {
            assert!(
                bounds.top() < *natural - px(0.5),
                "section {ix} is not stuck"
            );
        }
    }

    // Navigating to the last section stacks every header above it, gap-free.
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.navigate_sidebar_header(branch_sidebar::tags_section_storage_key().into(), cx)
        })
    });
    test_support::redraw(cx);
    let painted = sticky(cx);
    let list_top = cx.update(|_, app| {
        pane.read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .bounds()
            .top()
    });
    assert!(near(painted[0].1.top(), list_top));
    for pair in painted.windows(2) {
        assert!(near(pair[1].1.top(), pair[0].1.bottom()));
    }
    assert_eq!(painted.last().unwrap().0, *sections.last().unwrap());

    // A small gap separates a section from the preceding rows.
    let last_local = remote - 2;
    assert!(matches!(rows[last_local], BranchSidebarRow::Branch { .. }));
    set_offset(cx, px(tops.top(remote)) - px(400.0));
    let painted = sticky(cx);
    assert_stacks_touch(&painted);
    let (_, header, natural) = *painted.iter().find(|(ix, ..)| *ix == remote).unwrap();
    assert!(near(header.top(), natural));
    let branch = cx
        .debug_bounds(format!("branch_row_{repo_id}_{last_local}").leak())
        .unwrap();
    assert!(near(header.top() - branch.bottom(), px(10.0)));

    // Leaving the stack, the gap grows from zero rather than jumping.
    let rank = painted.iter().position(|(ix, ..)| *ix == remote).unwrap();
    let stacked: Pixels = painted[..rank]
        .iter()
        .map(|(_, bounds, _)| bounds.size.height)
        .sum();
    for (natural_y, gap) in [(-0.5, 0.0), (0.5, 0.5)] {
        set_offset(cx, px(tops.top(remote)) - stacked - row_height * natural_y);
        let painted = sticky(cx);
        assert_eq!(painted[rank].0, remote);
        assert!(
            near(
                painted[rank].1.top() - painted[rank - 1].1.bottom(),
                row_height * gap
            ),
            "gap at natural y {natural_y}"
        );
    }
}

#[gpui::test]
fn sticky_sidebar_pins_share_scrolling_filtering_and_virtualized_overflow(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let state = fixture(10_000);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
            view.sidebar_pane.update(cx, |pane, cx| {
                pane.sidebar_pinned_branches_by_repo.insert(
                    state.repos[0].spec.workdir.clone(),
                    (0..1_000)
                        .flat_map(|ix| {
                            [
                                format!("local:shared/topic-{ix:06}"),
                                format!("remote:origin/shared/topic-{ix:06}"),
                            ]
                        })
                        .collect(),
                );
                pane.sidebar_presentation_cache = SidebarPresentationCache::default();
                pane.sync_popover_pinned_branches(cx);
                cx.notify();
            });
        })
    });
    test_support::redraw(cx);
    let body = cx.debug_bounds("branch_sidebar_scroll_container").unwrap();
    assert!(
        cx.debug_bounds("sidebar_pinned_area").is_none(),
        "no nested pin viewport"
    );
    let pins = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert!(pane.rendered_rows < 200);
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert_eq!(p.pins.len(), 2_000);
            assert_eq!(&p.rows[..p.pins.len()], p.pins.as_ref());
            p.pins
        })
    });
    assert!(cx.debug_bounds("sidebar_pin_marker_0").is_some());
    assert!(cx.debug_bounds("sidebar_more_pins_bottom").is_some());
    scroll(cx, body.center(), point(px(0.0), px(-800.0)));
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert!(pane.branches_scroll.0.borrow().base_handle.offset().y < px(0.0));
            assert!(Rc::ptr_eq(
                &pane.branch_sidebar_presentation_cached().unwrap().pins,
                &pins
            ));
            assert!(pane.rendered_rows < 200);
        })
    });
    let overflow = cx.debug_bounds("sidebar_more_pins_top").unwrap();
    cx.simulate_click(overflow.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(cx.update(|_, app| matches!(
        test_support::popover_kind(view.read(app), app),
        Some(PopoverKind::SidebarPinnedOverflow { bottom: false, .. })
    )));
    // The menu keeps Tab: it walks the entries as the arrows do.
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            view.read(app)
                .popover_host
                .read(app)
                .context_menu_selected_ix_for_tests()
        })
    };
    cx.simulate_keystrokes("tab tab");
    let walked = selected(cx).expect("Tab selects an entry");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(selected(cx), Some(walked - 1), "Shift-Tab walks back");
    let entry = cx.debug_bounds("pin_overflow_entry_0").unwrap();
    cx.simulate_click(entry.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("sidebar_pin_marker_0").is_some(),
        "overflow reveals the natural pin"
    );
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branch_filter_query = "no matching refs".into();
            pane.sticky_context = None;
            cx.notify();
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert!(p.pins.is_empty());
            assert!(
                !p.rows
                    .iter()
                    .any(|row| matches!(row, BranchSidebarRow::Branch { .. }))
            );
            assert_eq!(
                pane.pinned_branches_for_test().len(),
                2_000,
                "filtering preserves stored pins"
            );
        })
    });
}

#[gpui::test]
fn sticky_sidebar_pinned_branch_interactions_highlight_only_the_clicked_copy(
    cx: &mut gpui::TestAppContext,
) {
    use crate::test_support::painted_control_quads as paint;
    use gitcomet_core::domain::{Commit, LogPage};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(4);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.history_state.selected_commit = Some(CommitId("a".into()));
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![Commit {
            id: CommitId("a".into()),
            parent_ids: Default::default(),
            summary: "Pinned branch tip".into(),
            author: "Test".into(),
            time: std::time::SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    }));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
            view.sidebar_pane.update(cx, |pane, cx| {
                pane.sidebar_pinned_branches_by_repo.insert(
                    state.repos[0].spec.workdir.clone(),
                    BTreeSet::from([
                        "group:local:shared".into(),
                        "group:remote:origin:shared".into(),
                        "local:shared/topic-000001".into(),
                        "remote:origin/shared/topic-000001".into(),
                    ]),
                );
                pane.sidebar_presentation_cache = SidebarPresentationCache::default();
                cx.notify();
            });
        })
    });
    // Tall enough that the tree copy is clear of the headers stuck at the
    // bottom edge, below the Worktrees section that opens the list.
    cx.simulate_resize(gpui::size(px(1100.0), px(1400.0)));
    test_support::redraw(cx);
    let theme = cx.update(|_, app| AppTheme::current(app));
    let selected_bg = crate::view::selected_row_bg(theme).into();
    for target in [
        BranchMenuTarget::local("shared/topic-000001"),
        BranchMenuTarget::remote("origin", "shared/topic-000001"),
    ] {
        let (group_member_ix, pin_ix, tree_ix, rows) = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let p = pane.branch_sidebar_presentation_cached().unwrap();
                let matching = |row: &BranchSidebarRow| {
                    matches!(row, BranchSidebarRow::Branch { target: candidate, .. } if candidate == &target)
                };
                (
                    p.pins.iter().position(matching).unwrap(),
                    p.pins.iter().rposition(matching).unwrap(),
                    p.rows.iter().rposition(matching).unwrap(),
                    p.rows,
                )
            })
        });
        assert_ne!(group_member_ix, pin_ix);
        let group_member_selector: &'static str =
            format!("pinned_branch_row_81_{group_member_ix}").leak();
        let pin_selector: &'static str = format!("pinned_branch_row_81_{pin_ix}").leak();
        let tree_selector: &'static str = format!("branch_row_81_{tree_ix}").leak();
        let tree_resting = paint(cx, tree_selector);
        let group_member_resting = paint(cx, group_member_selector);
        let pin = cx.debug_bounds(pin_selector).unwrap();
        cx.simulate_mouse_down(pin.center(), MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(pin.center(), MouseButton::Right, gpui::Modifiers::default());
        test_support::redraw(cx);
        assert!(
            paint(cx, pin_selector)
                .iter()
                .any(|(fill, _)| *fill == theme.active_overlay().into())
        );
        assert_eq!(
            paint(cx, tree_selector),
            tree_resting,
            "opening a pin's menu must not highlight its tree copy"
        );
        assert_eq!(
            paint(cx, group_member_selector),
            group_member_resting,
            "opening a pin's menu also highlighted its copy in a pinned group"
        );
        assert!(cx.debug_bounds("sidebar_sticky_selected_branch").is_none());
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.popover_host
                    .update(cx, |host, cx| host.close_popover(cx));
            });
        });
        test_support::redraw(cx);

        // Repeatedly switch between copies of the SAME branch. The commit and
        // cached rows stay identical; selection must follow the actual click.
        for clicked_selector in [
            pin_selector,
            group_member_selector,
            pin_selector,
            tree_selector,
            group_member_selector,
            pin_selector,
        ] {
            let bounds = cx.debug_bounds(clicked_selector).unwrap();
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            // The click also opens the row's details; fold them so the rows
            // stay the cached ones this test compares.
            cx.update(|_, app| {
                pane.update(app, |pane, cx| {
                    pane.open_details.fold_all();
                    cx.notify();
                })
            });
            cx.simulate_mouse_move(
                point(px(1000.0), px(1000.0)),
                None,
                gpui::Modifiers::default(),
            );
            test_support::redraw(cx);
            let pinned = clicked_selector != tree_selector;
            for copy_selector in [pin_selector, group_member_selector, tree_selector] {
                assert_eq!(
                    paint(cx, copy_selector)
                        .iter()
                        .any(|(fill, _)| *fill == selected_bg),
                    copy_selector == clicked_selector,
                    "only {clicked_selector} should be selected; checking {copy_selector}",
                );
            }
            assert_eq!(
                cx.debug_bounds("sidebar_sticky_selected_branch").is_some(),
                clicked_selector != pin_selector
            );
            if clicked_selector != pin_selector {
                assert_eq!(
                    cx.debug_bounds("sidebar_sticky_selected_branch"),
                    cx.debug_bounds(clicked_selector),
                    "the sticky selection must follow the clicked copy",
                );
            }
            if pinned {
                assert_eq!(paint(cx, tree_selector), tree_resting);
            }
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    assert_eq!(pane.selected_branch().unwrap().target, target);
                    assert!(Rc::ptr_eq(
                        &rows,
                        &pane.branch_sidebar_presentation_cached().unwrap().rows
                    ));
                    assert_eq!(
                        pane.sticky_context
                            .as_ref()
                            .unwrap()
                            .eligible_rows
                            .contains(&tree_ix),
                        !pinned
                    );
                    assert_eq!(
                        pane.sticky_context
                            .as_ref()
                            .unwrap()
                            .eligible_rows
                            .contains(&group_member_ix),
                        clicked_selector == group_member_selector,
                    );
                });
                assert_eq!(
                    view.read(app)
                        .main_pane
                        .read(app)
                        .history_view
                        .read(app)
                        .selected_branch_for_history_row(state.repos[0].id, true)
                        .unwrap()
                        .target,
                    target,
                    "pin clicks still identify the selected branch in history",
                );
            });
        }
    }
}

#[test]
fn sticky_sidebar_paths_include_both_targets_and_ignore_closed_or_filtered_paths() {
    let state = fixture(4);
    let repo = &state.repos[0];
    let selected = BranchMenuTarget::remote("origin", "shared/topic-000001");
    let rows = branch_sidebar::expanded_sidebar_rows(
        repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    let structure = crate::view::sidebar_sticky::SidebarStructure::new(&rows);
    assert_eq!(
        structure
            .active_path(
                &rows,
                &BranchMenuTarget::local("shared/topic-000000"),
                &crate::view::sidebar_search::SidebarSearch::new("", Default::default())
            )
            .len(),
        1
    );
    assert_eq!(
        structure
            .active_path(
                &rows,
                &selected,
                &crate::view::sidebar_search::SidebarSearch::new("", Default::default())
            )
            .len(),
        2
    );
    assert!(
        structure
            .active_path(
                &rows,
                &selected,
                &crate::view::sidebar_search::SidebarSearch::new("no-match", Default::default())
            )
            .is_empty()
    );
    let collapsed = BTreeSet::from([branch_sidebar::remote_group_storage_key("origin", "shared")]);
    let rows = branch_sidebar::expanded_sidebar_rows(
        repo,
        &collapsed,
        &Default::default(),
        "",
        &mut Default::default(),
    );
    let structure = crate::view::sidebar_sticky::SidebarStructure::new(&rows);
    assert!(
        structure
            .active_path(
                &rows,
                &selected,
                &crate::view::sidebar_search::SidebarSearch::new("", Default::default())
            )
            .is_empty()
    );
}

#[gpui::test]
fn sticky_sidebar_double_click_keeps_the_scrolled_branch_under_the_pointer(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{Commit, LogPage};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(1_000);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.history_state.selected_commit = Some(CommitId("a".into()));
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![Commit {
            id: CommitId("a".into()),
            parent_ids: Default::default(),
            summary: "Branch tip".into(),
            author: "Test".into(),
            time: std::time::SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    }));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    test_support::redraw(cx);
    let target = BranchMenuTarget::remote("origin", "shared/topic-000500");
    let ix = cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            let ix = p.rows.iter().position(|row| {
                matches!(row, BranchSidebarRow::Branch { target: candidate, .. } if candidate == &target)
            }).unwrap();
            let eligible = &pane.sticky_context.as_ref().unwrap().eligible_rows;
            let tops = pane.sidebar_row_tops_for_test();
            let before = tops.stack_height(eligible.iter().copied().take_while(|row| *row < ix));
            let handle = pane.branches_scroll.0.borrow();
            handle
                .base_handle
                .set_offset(point(px(0.0), -px(tops.top(ix) - before)));
            cx.notify();
            ix
        })
    });
    test_support::redraw(cx);
    let branch_selector: &'static str = format!("branch_row_81_{ix}").leak();
    let before = cx.debug_bounds(branch_selector).unwrap();
    let position = before.center();
    cx.simulate_click(position, gpui::Modifiers::default());
    test_support::redraw(cx);
    assert_eq!(
        cx.debug_bounds(branch_selector).unwrap(),
        before,
        "the first click must not move the branch out from under the second click"
    );
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    // A frame between the press and release must preserve click ownership too.
    test_support::redraw(cx);
    cx.simulate_event(gpui::MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    test_support::redraw(cx);
    assert!(
        cx.update(|_, app| matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::CheckoutRemoteBranchPrompt { remote, branch, .. })
                if remote == "origin" && branch == "shared/topic-000500"
        )),
        "the same-position double click must open the clicked branch's checkout prompt"
    );
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
        })
    });
    cx.simulate_mouse_move(
        point(px(900.0), px(500.0)),
        None,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    let sticky = cx.debug_bounds("sidebar_sticky_selected_branch").unwrap();
    assert!(
        sticky.top() > before.top(),
        "leaving the clicked row must apply the deferred sticky ancestors"
    );
    let viewport = cx.update(|_, app| {
        pane.read(app)
            .branches_scroll
            .0
            .borrow()
            .base_handle
            .bounds()
    });
    scroll(cx, viewport.center(), point(px(0.0), px(-400.0)));
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("sidebar_sticky_selected_branch").is_some(),
        "normal selected-branch stickiness must resume after the gesture"
    );
}

#[gpui::test]
fn sticky_selected_branches_follow_both_edges_and_survive_compaction(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(1_000);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    for target in [
        BranchMenuTarget::local("shared/topic-000500"),
        BranchMenuTarget::remote("origin", "shared/topic-000500"),
    ] {
        cx.simulate_resize(gpui::size(px(1000.0), px(800.0)));
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.branch_filter_query.clear();
                pane.set_selected_branch(state.repos[0].id, target.clone(), None, cx);
            })
        });
        test_support::redraw(cx);
        let (rows, eligible, selected_ix, tops, viewport, max_offset) = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let p = pane.branch_sidebar_presentation_cached().unwrap();
                let selected_ix = p.rows.iter().position(|row| matches!(row,
                    BranchSidebarRow::Branch { target: candidate, .. } if candidate == &target
                )).unwrap();
                let tops = pane.sidebar_row_tops_for_test();
                let handle = pane.branches_scroll.0.borrow();
                (
                    p.rows,
                    pane.sticky_context.as_ref().unwrap().eligible_rows.clone(),
                    selected_ix,
                    tops,
                    handle.base_handle.bounds(),
                    handle.base_handle.max_offset().y,
                )
            })
        });
        let row_height = px(tops.line());
        let rank = eligible.iter().position(|ix| *ix == selected_ix).unwrap();
        for offset in [
            px(0.0),
            px(tops.top(selected_ix)) - viewport.size.height / 2.0,
            max_offset,
        ] {
            cx.update(|_, app| {
                pane.update(app, |pane, cx| {
                    pane.branches_scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.0), -offset));
                    cx.notify();
                })
            });
            test_support::redraw(cx);
            let branch = cx.debug_bounds("sidebar_sticky_selected_branch").unwrap();
            assert!(branch.top() >= viewport.top());
            assert!(branch.bottom() <= viewport.bottom());
            if offset == px(0.0) {
                assert_eq!(
                    branch.top(),
                    viewport.bottom() - px(tops.stack_height(eligible[rank..].iter().copied()))
                );
            } else if offset == max_offset {
                assert_eq!(
                    branch.top(),
                    viewport.top() + px(tops.stack_height(eligible[..rank].iter().copied()))
                );
            } else {
                assert!((branch.top() - viewport.center().y).abs() < px(1.0));
            }
            let mut previous = viewport.top();
            for ix in eligible.iter() {
                let bounds = if *ix == selected_ix {
                    branch
                } else {
                    cx.debug_bounds(selector(*ix)).unwrap()
                };
                assert!(bounds.top() >= previous);
                previous = bounds.bottom();
            }
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    assert!(Rc::ptr_eq(
                        &rows,
                        &pane.branch_sidebar_presentation_cached().unwrap().rows
                    ));
                    assert!(Rc::ptr_eq(
                        &eligible,
                        &pane.sticky_context.as_ref().unwrap().eligible_rows
                    ));
                })
            });
        }
        let chrome = cx.update(|window, _| window.viewport_size().height - viewport.size.height);
        let sections = px(tops.stack_height(
            eligible
                .iter()
                .copied()
                .filter(|ix| rows[*ix].height() == branch_sidebar::RowHeight::Section),
        ));
        for (body_rows, count, selected_visible) in [
            (2.25, 7, true),
            (1.25, 6, false),
            (0.5, 0, false),
            (6.0, eligible.len(), true),
        ] {
            cx.simulate_resize(gpui::size(
                px(1000.0),
                chrome + sections + row_height * body_rows,
            ));
            test_support::redraw(cx);
            cx.update(|_, app| assert_eq!(pane.read(app).decorated_sidebar_rows().len(), count));
            assert_eq!(
                cx.debug_bounds("sidebar_sticky_selected_branch").is_some(),
                selected_visible
            );
            if count == 7 {
                assert!(
                    {
                        let menu = ancestor_menu(&pane, cx);
                        cx.debug_bounds(menu)
                    }
                    .is_some()
                );
            }
        }
        // A query with no matches hides the selected leaf and empty sections.
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.branch_filter_query = "no matching refs".into();
                cx.notify();
            })
        });
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_sticky_selected_branch").is_none());
        cx.update(|_, app| assert!(pane.read(app).decorated_sidebar_rows().is_empty()));
    }
}

#[gpui::test]
fn sticky_groups_navigate_at_edges_and_toggle_at_their_natural_position(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(500);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    for (target, key) in [
        (
            BranchMenuTarget::local("shared/topic-000100"),
            branch_sidebar::local_group_storage_key("shared"),
        ),
        (
            BranchMenuTarget::remote("origin", "shared/topic-000100"),
            branch_sidebar::remote_header_storage_key("origin"),
        ),
        (
            BranchMenuTarget::remote("origin", "shared/topic-000100"),
            branch_sidebar::remote_group_storage_key("origin", "shared"),
        ),
    ] {
        for hit in ["label", "icon", "chevron"] {
            cx.update(|_, app| {
                pane.update(app, |pane, cx| {
                    pane.set_active_repo_collapse_key(
                        branch_sidebar::remote_header_storage_key("origin").into(),
                        false,
                        cx,
                    );
                    pane.set_active_repo_collapse_key(key.clone().into(), false, cx);
                    pane.set_selected_branch(state.repos[0].id, target.clone(), None, cx);
                    pane.branches_scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.0), px(-1_000.0)));
                })
            });
            test_support::redraw(cx);
            let ix = cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    pane.branch_sidebar_presentation_cached()
                        .unwrap()
                        .structure
                        .headers[key.as_str()]
                })
            });
            let row = cx.debug_bounds(selector(ix)).unwrap();
            let toggle = cx
                .debug_bounds(format!("sidebar_group_toggle_{ix}").leak())
                .unwrap();
            let position = match hit {
                "chevron" => toggle.center(),
                "icon" => point(toggle.right() + px(14.0), row.center().y),
                _ => point(row.right() - px(50.0), row.center().y),
            };
            cx.simulate_click(position, gpui::Modifiers::default());
            test_support::redraw(cx);
            // Edge-held group rows navigate, including their chevron. Once
            // back at their natural position the same targets toggle.
            let navigated_offset = cx.update(|_, app| {
                let pane = pane.read(app);
                assert!(!branch_sidebar::is_collapsed(
                    &pane.collapsed_items_for_test(),
                    &key
                ));
                let handle = pane.branches_scroll.0.borrow();
                let offset = handle.base_handle.offset().y;
                assert_ne!(offset, px(-1_000.0));
                // Rows above differ in height (the Worktrees card), so place
                // the row by its own top.
                let natural_top = handle.base_handle.bounds().top()
                    + offset
                    + px(pane.sidebar_row_tops_for_test().top(ix));
                (offset, natural_top)
            });
            let row = cx.debug_bounds(selector(ix)).unwrap();
            assert!((row.top() - navigated_offset.1).abs() < px(0.5), "{key}");
            let toggle = cx
                .debug_bounds(format!("sidebar_group_toggle_{ix}").leak())
                .unwrap();
            let position = match hit {
                "chevron" => toggle.center(),
                "icon" => point(toggle.right() + px(14.0), row.center().y),
                _ => point(row.right() - px(50.0), row.center().y),
            };
            cx.simulate_click(position, gpui::Modifiers::default());
            test_support::redraw(cx);
            assert!(cx.debug_bounds("sidebar_sticky_selected_branch").is_none());
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    let p = pane.branch_sidebar_presentation_cached().unwrap();
                    let closed_ix = p.structure.headers[key.as_str()];
                    assert!(branch_sidebar::is_collapsed(
                        &pane.collapsed_items_for_test(),
                        &key
                    ));
                    assert!(
                        !pane
                            .sticky_context
                            .as_ref()
                            .unwrap()
                            .eligible_rows
                            .contains(&closed_ix)
                    );
                    let handle = pane.branches_scroll.0.borrow();
                    assert_eq!(
                        handle.base_handle.offset().y,
                        navigated_offset.0.max(-handle.base_handle.max_offset().y),
                        "toggling preserves the offset except for clamping a shortened list"
                    );
                    assert!(pane.pending_sidebar_navigation.is_none());
                })
            });
        }
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.set_active_repo_collapse_key(key.clone().into(), false, cx);
            })
        });
    }
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.set_selected_branch(
                state.repos[0].id,
                BranchMenuTarget::local("shared/topic-000100"),
                None,
                cx,
            );
            pane.branches_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-1_000.0)));
        })
    });
    test_support::redraw(cx);
    let compact_height = cx.update(|window, app| {
        let pane = pane.read(app);
        let viewport_height = pane
            .branches_scroll
            .0
            .borrow()
            .last_item_size
            .unwrap()
            .item
            .height;
        window.viewport_size().height - viewport_height
            + sidebar_section_height(AppTheme::current(app), ui_scale::current(app).percent) * 6.0
            + sidebar_list_row_height(AppTheme::current(app), ui_scale::current(app).percent) * 1.25
    });
    cx.simulate_resize(gpui::size(px(1000.0), compact_height));
    test_support::redraw(cx);
    let menu = {
        let menu = ancestor_menu(&pane, cx);
        cx.debug_bounds(menu)
    }
    .unwrap();
    cx.simulate_click(menu.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    let entry = cx.debug_bounds("context_menu_collapse_shared").unwrap();
    cx.simulate_click(entry.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(cx.debug_bounds("sidebar_sticky_selected_branch").is_none());
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert!(branch_sidebar::is_collapsed(
            &pane.collapsed_items_for_test(),
            &branch_sidebar::local_group_storage_key("shared")
        ));
        assert_eq!(
            pane.branches_scroll.0.borrow().base_handle.offset().y,
            px(-1_000.0)
        );
    });
    cx.simulate_resize(gpui::size(px(1000.0), px(800.0)));
    // A non-active group remains in the same tree position as it toggles,
    // allowing its row's keyboard activation to be checked after a pointer click.
    insert_branch(&mut state, "aaa/topic");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.sidebar_pane.update(cx, |pane, cx| {
                pane.sticky_context = None;
                pane.branches_scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            });
        })
    });
    test_support::redraw(cx);
    let key = branch_sidebar::local_group_storage_key("aaa");
    let ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers[key.as_str()]
        })
    });
    let bounds = cx
        .debug_bounds(format!("branch_group_{ix}").leak())
        .unwrap();
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.update(|_, app| {
        assert!(branch_sidebar::is_collapsed(
            &pane.read(app).collapsed_items_for_test(),
            &key
        ))
    });
    for keypress in ["enter", "space"] {
        cx.simulate_keystrokes(keypress);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(keypress).unwrap(),
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            assert_eq!(
                branch_sidebar::is_collapsed(&pane.read(app).collapsed_items_for_test(), &key),
                keypress == "space"
            );
            assert_eq!(
                pane.read(app)
                    .branches_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .y,
                px(0.0)
            );
        });
    }
}

#[gpui::test]
fn sticky_sidebar_selection_updates_without_rebuilding_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(100);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let rows = cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert_eq!(pane.sticky_context.as_ref().unwrap().eligible_rows.len(), 7);
            pane.set_selected_branch(
                state.repos[0].id,
                BranchMenuTarget::remote("origin", "shared/topic-000001"),
                None,
                cx,
            );
            p.rows
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            assert_eq!(
                pane.sticky_context.as_ref().unwrap().eligible_rows.len(),
                10
            );
            pane.set_selected_branch(
                state.repos[0].id,
                BranchMenuTarget::local("shared/topic-000001"),
                None,
                cx,
            );
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            assert_eq!(
                pane.sticky_context.as_ref().unwrap().eligible_rows.len(),
                8,
                "shared paths are deduplicated"
            );
            pane.set_selected_branch(
                state.repos[0].id,
                BranchMenuTarget::remote("origin", "shared/topic-000001"),
                None,
                cx,
            );
        })
    });
    test_support::redraw(cx);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("b".into()));
    // Only a history selection changed: the store observer must repaint the
    // active paths without changing the branch presentation.
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert!(Rc::ptr_eq(&p.rows, &rows));
            assert_eq!(pane.sticky_context.as_ref().unwrap().eligible_rows.len(), 7);
        })
    });
    for head in ["HEAD", "shared/deleted-branch"] {
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.head_branch = Loadable::Ready(head.into());
        repo.head_branch_rev += 1;
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state.clone(), cx);
            })
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            assert_eq!(
                pane.read(app)
                    .sticky_context
                    .as_ref()
                    .unwrap()
                    .eligible_rows
                    .len(),
                6
            )
        });
    }
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.navigate_sidebar_header(branch_sidebar::stash_section_storage_key().into(), cx);
        })
    });
    let next = Arc::make_mut(&mut state);
    next.repos[0].id = RepoId(82);
    next.repos[0].spec.workdir = "/tmp/gitcomet-next-sidebar".into();
    next.active_repo = Some(RepoId(82));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert!(pane.pending_sidebar_navigation.is_none());
        assert_eq!(
            pane.branches_scroll.0.borrow().base_handle.offset().y,
            px(0.0)
        );
    });
}

#[gpui::test]
fn inserting_a_tag_under_the_sticky_headers_keeps_the_visible_tags_in_place(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state =
        long_list_tests::fixture(1, CollapsedSidebarSection::Builtin(SidebarSection::Stashes));
    let tag = |number| Tag {
        name: format!("v{number}"),
        target: CommitId("a".into()),
        created: None,
    };
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.submodules = long_list_tests::fixture(
        1,
        CollapsedSidebarSection::Builtin(SidebarSection::Submodules),
    )
    .repos[0]
        .submodules
        .clone();
    repo.tags = Loadable::Ready(Arc::new((0..=50).map(|i| tag(2 * i)).collect()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let push = |cx: &mut gpui::VisualTestContext, state: Arc<AppState>| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
            })
        });
        test_support::redraw(cx);
    };
    cx.simulate_resize(gpui::size(px(1100.0), px(900.0)));
    push(cx, state.clone());
    let tags = cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            let top = p.structure.headers[branch_sidebar::stash_section_storage_key()] - 1;
            assert!(matches!(p.rows[top], BranchSidebarRow::SectionSpacer));
            let offset = pane.sidebar_row_tops_for_test().top(top);
            pane.branches_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), -px(offset)));
            cx.notify();
            p.structure.headers[branch_sidebar::tags_section_storage_key()]
        })
    });
    test_support::redraw(cx);
    let visible_tag_top = |cx: &mut gpui::VisualTestContext| {
        let ix = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let p = pane.branch_sidebar_presentation_cached().unwrap();
                p.rows.iter().position(|row| matches!(row, BranchSidebarRow::TagItem { name, .. } if name.as_ref()=="v88")).unwrap()
            })
        });
        let bounds = cx
            .debug_bounds(format!("tag_sidebar_row_{ix}").leak())
            .unwrap();
        assert!(bounds.top() >= cx.debug_bounds(selector(tags)).unwrap().bottom());
        bounds.top()
    };
    let before = visible_tag_top(cx);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(list) = &mut repo.tags else {
        unreachable!()
    };
    Arc::make_mut(list).push(tag(97));
    repo.tags_rev += 1;
    push(cx, state);
    assert_eq!(visible_tag_top(cx), before);
}

#[gpui::test]
fn sticky_sidebar_short_viewports_and_resizing_keep_content_accessible(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(1_000);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    insert_branch(&mut state, "aaa/first-branch");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        assert_eq!(
            pane.read(app)
                .branches_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y,
            px(0.0),
            "new content at the start must remain visible"
        )
    });
    let chrome = cx.update(|window, app| {
        let pane = pane.read(app);
        let size = pane.branches_scroll.0.borrow().last_item_size.unwrap();
        window.viewport_size().height - size.item.height
    });
    let h = cx.update(|_, app| {
        sidebar_list_row_height(AppTheme::current(app), ui_scale::current(app).percent)
    });
    let sections = cx.update(|_, app| {
        sidebar_section_height(AppTheme::current(app), ui_scale::current(app).percent) * 6.0
    });
    for (body_rows, expected) in [(1.25, 6), (0.5, 0), (6.0, 7)] {
        cx.simulate_resize(gpui::size(px(1000.0), chrome + sections + h * body_rows));
        test_support::redraw(cx);
        cx.update(|_, app| assert_eq!(pane.read(app).decorated_sidebar_rows().len(), expected));
        if expected == 6 {
            assert!(
                {
                    let menu = ancestor_menu(&pane, cx);
                    cx.debug_bounds(menu)
                }
                .is_some()
            );
        }
        assert_eq!(cx.debug_bounds(selector(0)).is_some(), expected != 0);
    }
    cx.simulate_resize(gpui::size(px(1000.0), px(800.0)));
    test_support::redraw(cx);
    let local = cx.debug_bounds(selector(0)).unwrap();
    scroll(cx, local.center(), point(px(0.0), px(-1_200.0)));
    test_support::redraw(cx);
    let (anchor, before) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            let tops = pane.sidebar_row_tops_for_test();
            let scroll = -f32::from(pane.branches_scroll.0.borrow().base_handle.offset().y);
            let ix = tops.first_at(scroll + 2.0 * tops.line());
            (p.rows[ix].clone(), (tops.top(ix) - scroll) / tops.line())
        })
    });
    // A new group ahead of the viewport must not shift the content being read.
    insert_branch(&mut state, "aaaa/new-branch");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
        })
    });
    test_support::redraw(cx);
    for (density, scale) in [
        (crate::appearance::UiDensity::Compact, 100),
        (crate::appearance::UiDensity::Spacious, 150),
    ] {
        cx.update(|_, app| {
            gitcomet_ui_kit::globals::set(
                app,
                crate::appearance::Appearance {
                    density,
                    ..Default::default()
                },
            );
            ui_scale::set_default(app, scale);
            view.update(app, |view, cx| view.notify_font_preferences_changed(cx));
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let p = pane.branch_sidebar_presentation_cached().unwrap();
                let ix = p
                    .rows
                    .iter()
                    .position(|row| crate::view::sidebar_sticky::same_row(row, &anchor))
                    .unwrap();
                let tops = pane.sidebar_row_tops_for_test();
                let scroll = -f32::from(pane.branches_scroll.0.borrow().base_handle.offset().y);
                let after = (tops.top(ix) - scroll) / tops.line();
                assert!((after - before).abs() < 0.01, "{before} -> {after}");
            })
        });
    }
}

#[test]
fn sticky_sidebar_ignores_legacy_top_level_collapse_and_requests_visible_data() {
    let state = fixture(4);
    let repo = &state.repos[0];
    let collapsed = BTreeSet::from([
        branch_sidebar::local_section_storage_key().to_string(),
        branch_sidebar::remote_section_storage_key().to_string(),
    ]);
    let rows = branch_sidebar::expanded_sidebar_rows(
        repo,
        &collapsed,
        &Default::default(),
        "",
        &mut Default::default(),
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, BranchSidebarRow::Branch { .. }))
            .count(),
        8
    );
    let request =
        sidebar_presentation::sidebar_data_request(&BTreeSet::new(), true, "", None, |_, _| true);
    assert!(request.worktrees && request.submodules && request.stashes);
}

#[test]
fn dropping_an_older_stash_preserves_the_newer_copy_with_its_own_reflog_time() {
    use gitcomet_core::domain::StashEntry;
    let mut state =
        long_list_tests::fixture(2, CollapsedSidebarSection::Builtin(SidebarSection::Stashes));
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let entry = |index, seconds| StashEntry {
        index,
        id: CommitId("aaa".into()),
        message: "On main: save".into(),
        created_at: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)),
    };
    let keys = |repo: &RepoState| {
        branch_sidebar::expanded_sidebar_rows(
            repo,
            &BTreeSet::new(),
            &Default::default(),
            "",
            &mut Default::default(),
        )
        .into_iter()
        .filter_map(|row| match row {
            BranchSidebarRow::StashItem { stash, .. } => Some(stash.key),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    repo.stashes = Loadable::Ready(Arc::new(vec![entry(0, 20), entry(1, 10)]));
    let before = keys(repo);
    let first = branch_sidebar::StashKey::find(repo.stashes.ready().unwrap(), |entry| {
        entry.id == before[0].id
    })
    .unwrap();
    assert_eq!(first, before[0]);
    repo.stashes = Loadable::Ready(Arc::new(vec![entry(0, 20)]));
    let after = keys(repo);
    let key = branch_sidebar::stash_row_key;
    assert_eq!(key(&after[0]), key(&before[0]));
    assert_ne!(key(&after[0]), key(&before[1]));
    let remaining = repo.stashes.ready().unwrap();
    assert_eq!(before[0].resolve(remaining), remaining.first());
    assert!(before[1].resolve(remaining).is_none());
}

#[test]
fn sticky_sidebar_stash_identity_survives_reindexing_and_invalidates_cached_rows() {
    let mut state =
        long_list_tests::fixture(2, CollapsedSidebarSection::Builtin(SidebarSection::Stashes));
    let mut cache = SidebarPresentationCache::default();
    let empty = BTreeMap::new();
    let before =
        sidebar_presentation::build_sidebar_presentation(&mut cache, &state, &empty, &empty, "")
            .unwrap();
    let old = before
        .rows
        .iter()
        .find(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
        .unwrap();
    let mut reindexed = old.clone();
    if let BranchSidebarRow::StashItem { stash, .. } = &mut reindexed {
        stash.index += 1;
    }
    assert!(crate::view::sidebar_sticky::same_row(old, &reindexed));
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    if let Loadable::Ready(stashes) = &mut repo.stashes {
        let mut updated = stashes.as_ref().clone();
        updated[0].id = CommitId("replacement".into());
        *stashes = Arc::new(updated);
    }
    repo.stashes_rev += 1;
    repo.branch_sidebar_rev += 1;
    let after =
        sidebar_presentation::build_sidebar_presentation(&mut cache, &state, &empty, &empty, "")
            .unwrap();
    assert!(!Rc::ptr_eq(&before.rows, &after.rows));
    let new = after
        .rows
        .iter()
        .find(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
        .unwrap();
    assert!(!crate::view::sidebar_sticky::same_row(old, new));
}

/// A tag row is its name: moving the tag keeps the row (and the scroll
/// position anchored on it) but must refresh its commit, or a click reveals
/// the commit the tag used to name.
#[test]
fn sticky_sidebar_tag_identity_follows_the_name_and_invalidates_cached_rows() {
    let mut state = long_list_tests::branch_fixture(1);
    let mut cache = SidebarPresentationCache::default();
    let empty = BTreeMap::new();
    let mut set_tag = |state: &mut Arc<AppState>, name: &str, target: &str, created| {
        let repo = &mut Arc::make_mut(state).repos[0];
        repo.tags = Loadable::Ready(Arc::new(vec![Tag {
            name: name.into(),
            target: CommitId(target.into()),
            created,
        }]));
        repo.tags_rev += 1;
        repo.branch_sidebar_rev += 1;
        let presentation =
            sidebar_presentation::build_sidebar_presentation(&mut cache, state, &empty, &empty, "")
                .unwrap();
        let row = presentation
            .rows
            .iter()
            .find(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
            .unwrap()
            .clone();
        (presentation.rows, row)
    };

    let (first_rows, first) = set_tag(&mut state, "v1.0", "before", None);
    let (moved_rows, moved) = set_tag(&mut state, "v1.0", "after", None);
    assert!(!Rc::ptr_eq(&first_rows, &moved_rows));
    assert!(matches!(
        &moved,
        BranchSidebarRow::TagItem { target, .. } if *target == CommitId("after".into())
    ));
    assert!(crate::view::sidebar_sticky::same_row(&first, &moved));

    let date = Some(std::time::UNIX_EPOCH);
    let (_, annotated) = set_tag(&mut state, "v1.0", "after", date);
    assert!(matches!(annotated, BranchSidebarRow::TagItem { created, .. } if created == date));

    let (_, renamed) = set_tag(&mut state, "v2.0", "after", date);
    assert!(matches!(
        &renamed,
        BranchSidebarRow::TagItem { name, .. } if name.as_ref() == "v2.0"
    ));
    assert!(!crate::view::sidebar_sticky::same_row(&moved, &renamed));
}

fn assert_no_sidebar_divider(cx: &mut gpui::VisualTestContext, header: Bounds<Pixels>) {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let near =
            |actual: f32, expected: Pixels| (actual - f32::from(expected) * scale).abs() < 1.0;
        let mut painted = false;
        for quad in window.painted_quads() {
            let r = quad.bounds;
            if !near(r.origin.x.0, header.left()) || !near(r.size.width.0, header.size.width) {
                continue;
            }
            let top = near(r.origin.y.0, header.top());
            let bottom = near(r.origin.y.0 + r.size.height.0, header.bottom());
            if top && bottom {
                painted = true;
                assert_eq!(quad.border_widths.top.0, 0.0);
                assert_eq!(quad.border_widths.bottom.0, 0.0);
            }
            assert!(
                !(top || bottom) || r.size.height.0 > scale,
                "divider at {header:?}"
            );
        }
        assert!(painted, "header at {header:?} should be painted");
    });
}

#[gpui::test]
fn sticky_sidebar_surfaces_and_pin_alignment_follow_theme_density_and_scale(
    cx: &mut gpui::TestAppContext,
) {
    use crate::test_support::painted_control_quads as paint;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(100);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
            view.sidebar_pane.update(cx, |pane, cx| {
                pane.sidebar_pinned_branches_by_repo.insert(
                    state.repos[0].spec.workdir.clone(),
                    BTreeSet::from([
                        "local:shared/topic-000001".into(),
                        "remote:origin/shared/topic-000050".into(),
                    ]),
                );
                pane.sidebar_presentation_cache = SidebarPresentationCache::default();
                pane.set_selected_branch(
                    state.repos[0].id,
                    BranchMenuTarget::remote("origin", "shared/topic-000050"),
                    None,
                    cx,
                );
            });
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    for key in [
        "gitcomet_light",
        "gitcomet_dark",
        "sunset_veil",
        "tokyo_night",
        "amber_dark",
    ] {
        for (density, scale) in [
            (crate::appearance::UiDensity::Compact, 100),
            (crate::appearance::UiDensity::Spacious, 150),
        ] {
            cx.update(|_, app| {
                gitcomet_ui_kit::globals::set(
                    app,
                    crate::appearance::Appearance {
                        density,
                        ..Default::default()
                    },
                );
                ui_scale::set_default(app, scale);
                view.update(app, |view, cx| {
                    view.notify_font_preferences_changed(cx);
                    view.set_theme(AppTheme::from_key(key).unwrap(), cx);
                });
            });
            test_support::redraw(cx);
            let theme = cx.update(|_, app| AppTheme::current(app));
            assert!(
                paint(cx, "pinned_branch_row_81_0")
                    .iter()
                    .any(|(fill, _)| *fill == theme.colors.sidebar.background.into())
            );
            let mut saw_top_stuck = false;
            let mut saw_bottom_stuck = false;
            for offset in [px(0.0), sidebar_list_row_height(theme, scale) * 6] {
                cx.update(|_, app| {
                    pane.read(app)
                        .branches_scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.0), -offset));
                });
                test_support::redraw(cx);
                let headers = cx.update(|_, app| {
                    pane.update(app, |pane, _| {
                        let p = pane.branch_sidebar_presentation_cached().unwrap();
                        pane.sticky_context
                            .as_ref()
                            .unwrap()
                            .eligible_rows
                            .iter()
                            .copied()
                            .filter_map(|ix| {
                                crate::view::sidebar_sticky::header_key(&p.rows[ix])?;
                                let tops = pane.sidebar_row_tops_for_test();
                                let handle = pane.branches_scroll.0.borrow();
                                let natural_top = handle.base_handle.bounds().top()
                                    + handle.base_handle.offset().y
                                    + px(tops.top(ix));
                                Some((ix, natural_top))
                            })
                            .collect::<Vec<_>>()
                    })
                });
                for (ix, natural_top) in headers {
                    let header = cx.debug_bounds(selector(ix)).unwrap();
                    let stuck = (header.top() - natural_top).abs() > px(0.5);
                    assert!(
                        paint(cx, selector(ix))
                            .iter()
                            .any(|(fill, _)| *fill == theme.colors.sidebar.background.into()),
                        "header {ix} should match the panel even when stuck",
                    );
                    saw_top_stuck |= stuck && header.top() > natural_top;
                    saw_bottom_stuck |= stuck && header.top() < natural_top;
                    assert_no_sidebar_divider(cx, header);
                }
            }
            assert!(saw_top_stuck && saw_bottom_stuck);
            assert!(
                paint(cx, "sidebar_sticky_selected_branch")
                    .iter()
                    .any(|(fill, _)| *fill == crate::view::selected_row_bg(theme).into())
            );
            assert!(cx.debug_bounds("sidebar_pinned_area").is_none());
            let local = cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    pane.branch_sidebar_presentation_cached()
                        .unwrap()
                        .structure
                        .headers[branch_sidebar::local_section_storage_key()]
                })
            });
            let header = cx.debug_bounds(selector(local)).unwrap();
            let pinned_row = cx.debug_bounds("pinned_branch_row_81_0").unwrap();
            let tree_row = cx.debug_bounds("sidebar_sticky_selected_branch").unwrap();
            let panel = cx.debug_bounds("branch_sidebar_scroll_container").unwrap();
            for row in [header, pinned_row, tree_row] {
                assert_eq!(row.left(), panel.left());
                assert_eq!(row.right(), panel.right());
            }
            let pin = cx.debug_bounds("sidebar_pin_marker_0").unwrap();
            let title = cx
                .debug_bounds(format!("sidebar_section_title_{local}").leak())
                .unwrap();
            let count = cx
                .debug_bounds(format!("sidebar_section_count_{local}").leak())
                .unwrap();
            let toggle = cx
                .debug_bounds(format!("sidebar_header_toggle_{local}").leak())
                .unwrap();
            assert_eq!(title.left(), pin.left());
            assert!(title.right() < count.left() && count.right() < toggle.left());
            let tab_bar = cx.debug_bounds("sidebar_header").unwrap();
            assert_no_sidebar_divider(cx, tab_bar);
            assert!(cx.debug_bounds("sidebar_pinned_heading").is_none());
        }
    }
}

#[gpui::test]
fn sticky_sidebar_pinned_groups_expand_cache_and_unpin_as_single_roots(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = fixture(2_000);
    insert_branch(&mut state, "shared/nested/leaf");
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    test_support::redraw(cx);
    let group_ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers["group:local:shared"]
        })
    });
    let group = cx.debug_bounds(selector(group_ix)).unwrap();
    cx.simulate_mouse_down(
        group.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        group.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    let pin = cx.debug_bounds("context_menu_pin_group").unwrap();
    cx.simulate_click(pin.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(cx.debug_bounds("sidebar_group_pin_marker_0").is_some());
    assert!(
        cx.debug_bounds("pinned_branch_group_1").is_some(),
        "nested folder is rendered"
    );
    assert!(cx.debug_bounds("pinned_branch_row_81_2").is_some());
    assert!(
        cx.debug_bounds("sidebar_pin_marker_2").is_none(),
        "inherited members are not individual pins"
    );
    let _pins = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert!(
                pane.rendered_rows < 200,
                "large pinned group must stay virtualized"
            );
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert_eq!(p.pins.len(), 2_003);
            p.pins
        })
    });
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branch_filter_query = "nothing matches this".into();
            pane.sync_popover_branch_filter(cx);
            cx.notify();
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            assert!(p.pins.is_empty());
            assert!(
                !p.rows
                    .iter()
                    .any(|row| matches!(row, BranchSidebarRow::Branch { .. }))
            );
        })
    });
    cx.update(|_, app| pane.update(app, |pane, cx| pane.clear_branch_filter(cx)));
    test_support::redraw(cx);
    // Nested folders and pinned roots retain their canonical collapse keys.
    let nested = cx.debug_bounds("pinned_sidebar_group_toggle_1").unwrap();
    cx.simulate_click(nested.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.update(|_, app| pane.update(app, |pane, _| {
        let p = pane.branch_sidebar_presentation_cached().unwrap();
        assert_eq!(p.pins.len(), 2_002);
        assert!(!p.pins.iter().any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "shared/nested/leaf")));
    }));
    let root = cx.debug_bounds("pinned_branch_group_0").unwrap();
    cx.simulate_click(root.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert_eq!(
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .pins
                    .len(),
                1
            );
            assert_eq!(
                pane.branches_scroll.0.borrow().base_handle.offset().y,
                px(0.0)
            );
            assert_eq!(
                pane.saved_sidebar_pinned_branches()[&state.repos[0].spec.workdir],
                BTreeSet::from(["group:local:shared".into()])
            );
        })
    });
    let root = cx.debug_bounds("pinned_branch_group_0").unwrap();
    cx.simulate_mouse_down(
        root.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        root.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    assert!(cx.debug_bounds("context_menu_unpin_group").is_some());
    assert!(cx.update(|_, app| matches!(
        test_support::popover_kind(view.read(app), app),
        Some(PopoverKind::BranchGroupMenu {
            section: BranchSection::Local,
            ..
        })
    )));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
        })
    });
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.toggle_sidebar_pin(state.repos[0].id, "group:remote:origin:shared".into(), cx);
        })
    });
    test_support::redraw(cx);
    // Bulk unpin counts roots, including closed and filtered-out groups, and
    // leaves the other section's pin intact.
    let local_ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers[branch_sidebar::local_section_storage_key()]
        })
    });
    let local_header = cx.debug_bounds(selector(local_ix)).unwrap();
    cx.simulate_mouse_down(
        local_header.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        local_header.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    let unpin = cx.debug_bounds("context_menu_unpin_all_local_1").unwrap();
    cx.simulate_click(unpin.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert_eq!(
                pane.pinned_branches_for_test(),
                BTreeSet::from(["group:remote:origin:shared".into()])
            );
            assert_eq!(
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .pins
                    .len(),
                2_001
            );
        })
    });
    let root = cx.debug_bounds("pinned_branch_group_0").unwrap();
    cx.simulate_mouse_down(
        root.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        root.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    let unpin = cx.debug_bounds("context_menu_unpin_group").unwrap();
    cx.simulate_click(unpin.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(cx.debug_bounds("sidebar_pinned_area").is_none());
    cx.update(|_, app| assert!(pane.read(app).saved_sidebar_pinned_branches().is_empty()));
}

#[gpui::test]
fn sticky_group_stays_while_selection_moves_to_a_sibling_branch(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{Commit, LogPage};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    // The head is outside the group, so only the selection keeps it stuck.
    let mut state = long_list_tests::branch_fixture(200);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    if let Loadable::Ready(branches) = &mut repo.branches {
        Arc::make_mut(branches)[101].target = CommitId("b".into());
    }
    let commit = |id: &str| Commit {
        id: CommitId(id.into()),
        parent_ids: Default::default(),
        summary: id.into(),
        author: "Test".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    };
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![commit("b"), commit("a")],
        next_cursor: None,
    }));
    repo.history_state.selected_commit = Some(CommitId("a".into()));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        });
    });
    test_support::redraw(cx);
    let first = BranchMenuTarget::local("shared/topic-000100");
    let sibling = BranchMenuTarget::local("shared/topic-000101");
    let (group_ix, sibling_ix) = cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.selected_branch = Some(SelectedBranch {
                repo_id: RepoId(81),
                target: first.clone(),
            });
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            let group_ix = p.structure.headers[&SharedString::from(
                branch_sidebar::local_group_storage_key("shared"),
            )];
            let row_of = |target: &BranchMenuTarget| {
                p.rows
                    .iter()
                    .position(|row| matches!(row, BranchSidebarRow::Branch { target: candidate, .. } if candidate == target))
                    .unwrap()
            };
            let first_ix = row_of(&first);
            let sibling_ix = row_of(&sibling);
            // The group's own row is far above; both branches sit lower down.
            let tops = pane.sidebar_row_tops_for_test();
            pane.branches_scroll.0.borrow().base_handle.set_offset(point(
                px(0.0),
                -(px(tops.top(first_ix)) - px(tops.line()) * 4.0),
            ));
            cx.notify();
            (group_ix, sibling_ix)
        })
    });
    test_support::redraw(cx);
    let group = selector(group_ix);
    assert!(
        cx.debug_bounds(group).is_some(),
        "the selected branch keeps its group stuck"
    );

    let branch: &'static str = format!("branch_row_81_{sibling_ix}").leak();
    let at = cx.debug_bounds(branch).unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds(group).is_some(),
        "the group stays stuck while the sibling's commit is being selected"
    );
    test_support::drain_store_worker(&view, cx);
    test_support::redraw_from_store(&view, cx);
    let selected_commit = cx.update(|_, app| {
        pane.read(app)
            .active_repo()
            .and_then(|repo| repo.history_state.selected_commit.clone())
    });
    assert_eq!(selected_commit, Some(CommitId("b".into())));
    assert!(
        cx.debug_bounds(group).is_some(),
        "the group stays stuck once the sibling is selected, without moving the pointer"
    );
    cx.simulate_mouse_move(
        point(px(900.0), px(500.0)),
        None,
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds(group).is_some(),
        "the sibling's own path keeps the group stuck"
    );
}

/// A section of rows an extension places after the worktrees: rows with and
/// without a detail, and a group that starts folded. With `header_clicks` its
/// header has an action of its own, which counts its runs there.
struct ContributedSection {
    header_clicks: Option<std::rc::Rc<std::cell::Cell<usize>>>,
}

impl gitcomet_extension_api::Extension for ContributedSection {
    fn id(&self) -> gitcomet_extension_api::ExtensionId {
        gitcomet_extension_api::ExtensionId::new("com.example.sessions").unwrap()
    }

    fn register(&self, r: &mut gitcomet_extension_api::Registrar) {
        use gitcomet_extension_api::*;
        let header_clicks = self.header_clicks.clone();
        r.sidebar_provider(
            "sessions",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let row = |ix: usize| {
                    let row = SidebarRow::new(
                        format!("session-{ix}"),
                        format!("session {ix}"),
                        HostedAction::new("Open", |_| {}),
                    );
                    if ix.is_multiple_of(2) {
                        row.with_detail(
                            SidebarLine::new()
                                .with(SidebarSpan::text("waiting", SidebarTone::Secondary)),
                        )
                    } else {
                        row
                    }
                };
                let section =
                    SidebarSectionRows::new("sessions", "Sessions", (0..30).map(row).collect())
                        .with_icon("icons/terminal.svg")
                        .with_placement(SidebarPlacement::After(BuiltinSection::Worktrees))
                        .with_group(
                            SidebarGroup::new("stopped", "5 stopped", (30..35).map(row).collect())
                                .collapsed_by_default(),
                        );
                vec![match header_clicks.clone() {
                    Some(clicks) => section.with_header_action(HostedAction::new(
                        "Open the sessions view",
                        move |_| clicks.set(clicks.get() + 1),
                    )),
                    None => section,
                }]
            }),
        );
    }
}

#[gpui::test]
fn every_section_header_scrolls_when_stuck_and_folds_in_place_beside_a_contributed_one(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        crate::view::extension_host::install(
            gitcomet_extension_api::Registry::build(vec![Box::new(ContributedSection {
                header_clicks: None,
            })])
            .unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    // The checked-out branch sits in no group, so only section headers stack.
    let mut state = long_list_tests::branch_fixture(1_000);
    Arc::make_mut(&mut state).repos[0].worktrees = long_list_tests::fixture(
        40,
        CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
    )
    .repos[0]
        .worktrees
        .clone();
    Arc::make_mut(&mut state).repos[0].stashes = long_list_tests::fixture(
        100,
        CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
    )
    .repos[0]
        .stashes
        .clone();
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        });
        crate::view::extension_host::window_opened(&view, app);
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    let (keys, contributed, rows) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            let keys: Vec<SharedString> = presentation
                .structure
                .sections
                .iter()
                .map(|ix| {
                    crate::view::sidebar_sticky::header_key(&presentation.rows[*ix])
                        .unwrap()
                        .clone()
                })
                .collect();
            let contributed = keys
                .iter()
                .position(|key| key.starts_with("section:extension:"))
                .expect("the contributed section is one of the sections");
            (keys, contributed, presentation.rows.len())
        })
    });
    assert_eq!(
        keys.len(),
        7,
        "the six built-in sections and the contributed one"
    );
    assert_eq!(
        keys[contributed - 1].as_ref(),
        branch_sidebar::SidebarSection::Worktrees.storage_key(),
        "placed after the worktrees"
    );
    assert!(cx.debug_bounds("sidebar_contribution_header_0").is_some());

    // Where the list sits, each header's row, and how far the list can scroll.
    let measure = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let tops = pane.sidebar_row_tops_for_test();
                let handle = pane.branches_scroll.0.borrow();
                let viewport = handle.base_handle.bounds();
                let scroll = -f32::from(handle.base_handle.offset().y);
                let headers: Vec<usize> = keys
                    .iter()
                    .map(|key| presentation.structure.headers[key])
                    .collect();
                let natural: Vec<f32> = headers.iter().map(|ix| tops.top(*ix) - scroll).collect();
                let at_end = (scroll - (tops.total() - f32::from(viewport.size.height)).max(0.0))
                    .abs()
                    < 0.5;
                (
                    viewport,
                    tops.height(headers[0]),
                    headers,
                    natural,
                    at_end,
                    presentation.rows.len(),
                )
            })
        })
    };
    let scrolled = std::cell::Cell::new(0);
    let folded = std::cell::Cell::new(0);
    let click_header = |cx: &mut gpui::VisualTestContext, rank: usize, from: &str| {
        let (viewport, _, headers, natural, ..) = measure(cx);
        let bounds = cx
            .debug_bounds(selector(headers[rank]))
            .unwrap_or_else(|| panic!("header {rank} is painted before a click from {from}"));
        let in_place = (f32::from(bounds.top() - viewport.top()) - natural[rank]).abs() < 0.5;
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        test_support::redraw(cx);
        test_support::redraw(cx);
        if in_place {
            // Where its section starts the click folds it, and the next
            // unfolds it. Only the last header has no section after it.
            let (.., headers, _, _, row_count) = measure(cx);
            assert!(
                row_count < rows,
                "header {rank} folds its section in place ({from})"
            );
            if let Some(next) = headers.get(rank + 1) {
                assert_eq!(
                    *next,
                    headers[rank] + 1,
                    "the next header follows immediately ({from})"
                );
            }
            let bounds = cx.debug_bounds(selector(headers[rank])).unwrap();
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            test_support::redraw(cx);
            test_support::redraw(cx);
            assert_eq!(measure(cx).5, rows, "and unfolds it again ({from})");
            folded.set(folded.get() + 1);
            return;
        }
        scrolled.set(scrolled.get() + 1);
        let (viewport, line, headers, natural, at_end, row_count) = measure(cx);
        assert_eq!(
            row_count, rows,
            "a stuck header's click folds nothing ({from})"
        );
        let painted = cx
            .debug_bounds(selector(headers[rank]))
            .unwrap_or_else(|| panic!("header {rank} is painted after a click from {from}"));
        let y = f32::from(painted.top() - viewport.top());
        assert!(
            (y - natural[rank]).abs() < 0.5,
            "header {rank} sits on its own section after a click from {from}: \
                 drawn at {y}, its rows start at {}",
            natural[rank]
        );
        if !at_end {
            assert!(
                (y - rank as f32 * line).abs() < 0.5,
                "header {rank} lands under the {rank} stacked before it ({from}): at {y}"
            );
        }
        for (before, ix) in headers[..rank].iter().enumerate() {
            let stacked = cx.debug_bounds(selector(*ix)).unwrap();
            assert!(
                (f32::from(stacked.top() - viewport.top()) - before as f32 * line).abs() < 0.5,
                "header {before} stays stacked above header {rank} ({from})"
            );
        }
    };

    // Down the list each header is clicked in the bottom stack, back up in
    // the top stack, and a second click finds it where its section starts.
    // A header already in place when clicked folds instead of scrolling.
    for rank in 0..keys.len() {
        click_header(cx, rank, "the bottom stack");
        click_header(cx, rank, "its own place");
    }
    for rank in (0..keys.len()).rev() {
        click_header(cx, rank, "the top stack");
    }
    // The contributed header from either stack, between its neighbours.
    click_header(cx, keys.len() - 1, "the bottom stack");
    click_header(cx, contributed, "the top stack");
    click_header(cx, 0, "the top stack");
    click_header(cx, contributed, "the bottom stack");
    click_header(cx, contributed + 1, "the bottom stack");
    click_header(cx, contributed - 1, "the top stack");
    assert!(
        folded.get() >= keys.len(),
        "every header folded in place: {}",
        folded.get()
    );
    assert!(
        scrolled.get() >= keys.len(),
        "and scrolled from a stack: {}",
        scrolled.get()
    );

    let go_to = |cx: &mut gpui::VisualTestContext, rank: usize| {
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.navigate_sidebar_header(keys[rank].clone(), cx)
            })
        });
        test_support::redraw(cx);
        test_support::redraw(cx);
    };
    for (rank, away) in [(0, keys.len() - 1), (keys.len() - 2, 0), (contributed, 0)] {
        go_to(cx, rank);
        let ix = measure(cx).2[rank];
        let header = cx.debug_bounds(selector(ix)).unwrap();
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        test_support::redraw(cx);
        assert!(
            measure(cx).5 < rows,
            "{} folded before scrolling",
            keys[rank]
        );
        go_to(cx, away);
        let (viewport, _, headers, natural, ..) = measure(cx);
        let stuck = cx.debug_bounds(selector(headers[rank])).unwrap();
        assert!((f32::from(stuck.top() - viewport.top()) - natural[rank]).abs() > 0.5);
        click_header(cx, rank, "a folded section at the edge");
    }
}

#[gpui::test]
fn opening_a_folded_section_reveals_its_rows_when_they_arrive_unless_the_user_scrolled(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::Tag;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let key = branch_sidebar::tags_section_storage_key();
    let mut state = fixture(80);
    let push = |cx: &mut gpui::VisualTestContext, state: Arc<AppState>| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
            })
        });
        test_support::redraw(cx);
    };
    let offset = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.read(app)
                .branches_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
        })
    };
    for manual in [false, true] {
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.tags = Loadable::NotLoaded;
        repo.tags_rev += 1;
        push(cx, state.clone());
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.set_active_repo_collapse_key(
                    branch_sidebar::section_fold_storage_key(key).into(),
                    true,
                    cx,
                );
                pane.branches_scroll
                    .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            })
        });
        test_support::redraw(cx);
        let ix = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .structure
                    .headers[key]
            })
        });
        let header = cx.debug_bounds(selector(ix)).unwrap();
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        test_support::redraw(cx);
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.tags = Loadable::Loading;
        repo.tags_rev += 1;
        push(cx, state.clone());
        let loading = offset(cx);
        assert!(loading < px(-500.0));
        if manual {
            scroll(cx, header.center(), point(px(0.0), px(350.0)));
            test_support::redraw(cx);
            assert!(offset(cx) > loading);
        }
        let before = offset(cx);
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.tags = Loadable::Ready(Arc::new(
            (0..80)
                .map(|i| Tag {
                    name: format!("tag-{i}"),
                    target: CommitId(format!("{i:040x}").into()),
                    created: None,
                })
                .collect(),
        ));
        repo.tags_rev += 1;
        push(cx, state.clone());
        test_support::redraw(cx);
        if manual {
            assert_eq!(offset(cx), before);
        } else {
            assert!(
                offset(cx) < loading,
                "scroll to the loaded list, not the placeholder"
            );
            assert!(
                cx.debug_bounds(format!("tag_sidebar_row_{}", ix + 6).leak())
                    .is_some()
            );
        }
    }
}

#[gpui::test]
fn a_contributed_header_runs_its_own_action_where_its_section_starts(
    cx: &mut gpui::TestAppContext,
) {
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    cx.update(|cx| {
        crate::view::extension_host::install(
            gitcomet_extension_api::Registry::build(vec![Box::new(ContributedSection {
                header_clicks: Some(clicks.clone()),
            })])
            .unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = long_list_tests::branch_fixture(1_000);
    Arc::make_mut(&mut state).repos[0].worktrees = long_list_tests::fixture(
        40,
        CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
    )
    .repos[0]
        .worktrees
        .clone();
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state.clone(), cx);
            view.set_sidebar_collapsed(false, cx);
        });
        crate::view::extension_host::window_opened(&view, app);
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    let scroll = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.read(app)
                .branches_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
        })
    };
    let header = |cx: &mut gpui::VisualTestContext, key: &str| {
        let ix = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                *presentation
                    .structure
                    .headers
                    .iter()
                    .find(|(candidate, _)| candidate.starts_with(key))
                    .unwrap_or_else(|| panic!("no header {key}"))
                    .1
            })
        });
        cx.debug_bounds(selector(ix))
            .unwrap_or_else(|| panic!("header {key} is painted"))
    };
    let click = |cx: &mut gpui::VisualTestContext, key: &str| {
        let bounds = header(cx, key);
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        test_support::redraw(cx);
        test_support::redraw(cx);
    };

    // Below forty worktrees the header waits in the bottom stack, away from
    // its rows: a click there scrolls to them and leaves the action alone.
    assert_eq!(scroll(cx), px(0.0));
    click(cx, "section:extension:");
    let at_section = scroll(cx);
    assert!(
        at_section < px(0.0),
        "the stuck header scrolls to its section"
    );
    assert_eq!(clicks.get(), 0);

    // Where its section starts, the click is the extension's.
    click(cx, "section:extension:");
    assert_eq!(clicks.get(), 1);
    assert_eq!(scroll(cx), at_section, "and the list stays where it is");

    // The chevron folds the section there whatever the header's click does.
    let click_chevron = |cx: &mut gpui::VisualTestContext| {
        let (ix, items) = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let ix = presentation
                    .rows
                    .iter()
                    .position(|row| matches!(row, BranchSidebarRow::ContributionHeader { .. }))
                    .unwrap();
                let items = presentation
                    .rows
                    .iter()
                    .filter(|row| matches!(row, BranchSidebarRow::ContributionItem { .. }))
                    .count();
                (ix, items)
            })
        });
        let chevron = cx
            .debug_bounds(format!("sidebar_header_toggle_{ix}").leak())
            .expect("the header draws its chevron");
        cx.simulate_click(chevron.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        test_support::redraw(cx);
        test_support::redraw(cx);
        items
    };
    assert_eq!(click_chevron(cx), 30, "open until the chevron is clicked");
    click(cx, "section:extension:");
    assert_eq!(
        clicks.get(),
        1,
        "opening a folded section leaves its action alone"
    );
    assert_eq!(click_chevron(cx), 30, "the header click unfolded it");
    assert_eq!(click_chevron(cx), 0, "folded by the first click");
    assert_eq!(click_chevron(cx), 30, "and unfolded by the second");
    assert_eq!(clicks.get(), 1, "the chevron leaves the action alone");
    click_chevron(cx);
    assert_eq!(scroll(cx), at_section, "and the list stays where it is");

    // From the top stack it scrolls back again.
    click(cx, branch_sidebar::tags_section_storage_key());
    assert!(scroll(cx) < at_section);
    click(cx, "section:extension:");
    assert_eq!(scroll(cx), at_section);
    assert_eq!(clicks.get(), 1);
}
