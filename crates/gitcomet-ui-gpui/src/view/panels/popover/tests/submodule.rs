use super::*;

#[gpui::test]
fn backing_out_of_submodule_trust_restores_the_add_form(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_core::services::SubmoduleTrustTarget;
    use gitcomet_state::model::{SubmoduleTrustPromptOperation, SubmoduleTrustPromptState};

    let repo_id = RepoId(1);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/parent".into(),
        },
    );
    repo.open = Loadable::Ready(());
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        submodule_trust_prompt: Some(SubmoduleTrustPromptState {
            repo_id,
            operation: SubmoduleTrustPromptOperation::Add {
                url: "../library".into(),
                path: "vendor/library".into(),
                branch: Some("stable".into()),
                name: Some("library-alias".into()),
                force: true,
            },
            sources: vec![SubmoduleTrustTarget {
                submodule_path: "vendor/library".into(),
                display_source: "../library".into(),
                local_source_path: "/library".into(),
            }],
        }),
        ..AppState::test_default()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        window.activate();
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx);
        });
    });
    crate::view::test_support::redraw(cx);
    let back = cx
        .debug_bounds("submodule_trust_cancel")
        .expect("Back button");
    crate::view::panels::tests::simulate_counted_click(cx, back.center(), 1);
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("submodule_trust_cancel").is_none());
    assert!(cx.debug_bounds("submodule_add_advanced_toggle").is_some());
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        for (input, expected) in [
            (&host.submodule_url_input, "../library"),
            (&host.submodule_path_input, "vendor/library"),
            (&host.submodule_branch_input, "stable"),
            (&host.submodule_name_input, "library-alias"),
        ] {
            assert_eq!(input.read(app).text(), expected);
        }
        assert!(host.submodule_add_advanced_expanded);
        assert!(host.submodule_force_enabled);
        assert_window_focus(
            window,
            app,
            host.submodule_url_input.read(app).focus_handle(),
            "Back returns focus to the URL input",
        );
    });
}

#[gpui::test]
fn submodule_add_advanced_toggle_keeps_its_geometry_when_focused(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::submodule(RepoId(1), SubmodulePopoverKind::AddPrompt),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    let unfocused = cx
        .debug_bounds("submodule_add_advanced_toggle")
        .expect("expected the Advanced toggle before focus");
    let unfocused_label = cx
        .debug_bounds("submodule_add_advanced_label")
        .expect("expected the Advanced label before focus");

    cx.update(|window, app| {
        let focus_handle = view
            .read(app)
            .popover_host
            .read(app)
            .submodule_advanced_focus_handle
            .clone();
        window.focus(&focus_handle, app);
        let _ = window.draw(app);
    });

    let focused = cx
        .debug_bounds("submodule_add_advanced_toggle")
        .expect("expected the Advanced toggle after focus");
    let focused_label = cx
        .debug_bounds("submodule_add_advanced_label")
        .expect("expected the Advanced label after focus");
    assert_eq!(
        focused.size, unfocused.size,
        "the reserved focus border must keep the Advanced row geometry stable",
    );
    assert_eq!(
        focused_label, unfocused_label,
        "the reserved focus border must keep the Advanced label in place",
    );
}

#[gpui::test]
fn submodule_add_popover_tabs_through_advanced_fields_and_wraps(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::submodule(RepoId(1), SubmodulePopoverKind::AddPrompt),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_url_input.read(app).focus_handle(),
            "expected submodule add to focus the URL input first",
        );
    });

    // Fill the required fields so the Add button is enabled and participates
    // in the tab order.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.submodule_url_input.update(cx, |input, cx| {
                    input.set_text("https://example.com/org/repo.git", cx);
                });
                host.submodule_path_input.update(cx, |input, cx| {
                    input.set_text("vendor/repo", cx);
                });
            });
        });
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_path_input.read(app).focus_handle(),
            "expected Tab to move from submodule URL to path",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_branch_input.read(app).focus_handle(),
            "expected Tab to move from path to branch",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_advanced_focus_handle.clone(),
            "expected Tab to move from branch to Advanced",
        );
    });

    simulate_key_press(cx, "enter");
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.submodule_add_advanced_expanded,
            "expected Enter to expand Advanced fields"
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_name_input.read(app).focus_handle(),
            "expected Tab to move from Advanced to the logical name input",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_force_focus_handle.clone(),
            "expected Tab to move from the logical name input to Force reuse",
        );
    });

    simulate_key_press(cx, "space");
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.submodule_force_enabled,
            "expected Space to toggle Force reuse on"
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_focus.cancel.clone(),
            "expected Tab to move from Force reuse to Cancel",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_focus.submit.clone(),
            "expected Tab to move from Cancel to Add",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_url_input.read(app).focus_handle(),
            "expected Tab to wrap from Add back to URL",
        );
    });

    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.submodule_focus.submit.clone(),
            "expected Shift-Tab to wrap from URL back to Add",
        );
    });
}

#[gpui::test]
fn submodule_add_popover_escape_closes_from_advanced_toggle(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::submodule(RepoId(1), SubmodulePopoverKind::AddPrompt),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                window.focus(&host.submodule_advanced_focus_handle, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    simulate_key_press(cx, "escape");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        !is_open,
        "expected Escape to close submodule popover from Advanced"
    );
}

/// A window with two repositories open, `CLONED` and `IN_FRONT`, and what
/// shows each state the store publishes for it.
mod a_trust_prompt_for_a_tab_behind {
    use super::*;
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_core::services::SubmoduleTrustTarget;
    use gitcomet_state::model::{
        SubmoduleTrustCheckOperation, SubmoduleTrustCheckState, SubmoduleTrustPromptOperation,
        SubmoduleTrustPromptState,
    };

    const CLONED: RepoId = RepoId(1);
    const IN_FRONT: RepoId = RepoId(2);

    fn two_repositories() -> AppState {
        let repo = |id, workdir: &str| {
            let mut repo = RepoState::new_opening(
                id,
                RepoSpec {
                    workdir: workdir.into(),
                },
            );
            repo.open = Loadable::Ready(());
            repo
        };
        AppState {
            repos: vec![repo(CLONED, "/cloned"), repo(IN_FRONT, "/in-front")],
            active_repo: Some(IN_FRONT),
            ..AppState::test_default()
        }
    }

    fn checking() -> Option<SubmoduleTrustCheckState> {
        Some(SubmoduleTrustCheckState {
            repo_id: CLONED,
            operation: SubmoduleTrustCheckOperation::Update,
        })
    }

    fn asking() -> Option<SubmoduleTrustPromptState> {
        Some(SubmoduleTrustPromptState {
            repo_id: CLONED,
            operation: SubmoduleTrustPromptOperation::Update,
            sources: vec![SubmoduleTrustTarget {
                submodule_path: "vendor/library".into(),
                display_source: "../library".into(),
                local_source_path: "/library".into(),
            }],
        })
    }

    fn open_window(
        cx: &mut gpui::TestAppContext,
    ) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, _| window.activate());
        (view, cx)
    }

    /// Publishes `state` and answers the popover open once it is drawn.
    fn shown(
        view: &gpui::Entity<GitCometView>,
        state: AppState,
        cx: &mut gpui::VisualTestContext,
    ) -> Option<PopoverKind> {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                crate::view::test_support::push_test_state(this, Arc::new(state), cx);
            });
        });
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        })
    }

    fn trust_dialog() -> Option<PopoverKind> {
        Some(PopoverKind::submodule(
            CLONED,
            SubmodulePopoverKind::TrustConfirm,
        ))
    }

    /// Saves the window with the question waiting behind another tab, and
    /// with it open where the pointer chose its tab, in both themes.
    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "renders the submodule trust prompt using the native text backend and a GPU"]
    fn trust_prompt_on_tab_return_visual_capture() {
        let mut cx = gpui::HeadlessAppContext::with_platform(
            gpui_platform::current_platform(true).text_system(),
            Arc::new(crate::assets::GitCometAssets::default()),
            || {
                Some(Box::new(
                    gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
                ))
            },
        );
        let directory = std::env::var_os("GITCOMET_TRUST_PROMPT_PREVIEWS").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/trust-prompt-preview")
            },
            std::path::PathBuf::from,
        );
        std::fs::create_dir_all(&directory).unwrap();
        let where_the_tab_was_chosen = point(px(150.0), px(52.0));
        for (theme_name, theme) in [
            ("dark", AppTheme::gitcomet_dark()),
            ("light", AppTheme::gitcomet_light()),
        ] {
            let (store, events) = AppStore::new_test(Arc::new(TestBackend));
            let handle = cx
                .open_window(gpui::size(px(1280.0), px(800.0)), |window, app| {
                    app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
                })
                .unwrap();
            let mut show = |state: AppState, name: &str| {
                handle
                    .update(&mut cx, |view, _window, cx| {
                        view.set_theme(theme, cx);
                        crate::view::test_support::push_test_state(view, Arc::new(state), cx);
                    })
                    .unwrap();
                cx.run_until_parked();
                cx.update_window(handle.into(), |_, window, app| {
                    window.refresh();
                    let _ = window.draw(app);
                    window.dispatch_event(
                        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                            position: where_the_tab_was_chosen,
                            pressed_button: None,
                            modifiers: gpui::Modifiers::default(),
                        }),
                        app,
                    );
                    let _ = window.draw(app);
                })
                .unwrap();
                let open = handle
                    .update(&mut cx, |view, _window, cx| {
                        view.popover_host.read(cx).popover_kind_for_tests()
                    })
                    .unwrap();
                cx.capture_screenshot(handle.into())
                    .unwrap()
                    .save(directory.join(format!("{theme_name}-{name}.png")))
                    .unwrap();
                open
            };
            let asked_behind = AppState {
                submodule_trust_prompt: asking(),
                ..two_repositories()
            };
            assert_eq!(show(asked_behind.clone(), "asked-behind"), None);
            let in_front = AppState {
                active_repo: Some(CLONED),
                ..asked_behind
            };
            assert_eq!(show(in_front, "tab-in-front"), trust_dialog());
        }
    }

    #[gpui::test]
    fn the_question_waits_until_its_tab_comes_to_the_front(cx: &mut gpui::TestAppContext) {
        let (view, cx) = open_window(cx);
        let behind = two_repositories();
        assert_eq!(shown(&view, behind.clone(), cx), None);

        let asked_behind = AppState {
            submodule_trust_prompt: asking(),
            ..behind
        };
        assert_eq!(shown(&view, asked_behind.clone(), cx), None);

        let in_front = AppState {
            active_repo: Some(CLONED),
            ..asked_behind
        };
        assert_eq!(shown(&view, in_front, cx), trust_dialog());
    }

    #[gpui::test]
    fn the_check_still_running_shows_once_its_tab_comes_to_the_front(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = open_window(cx);
        let checking_behind = AppState {
            submodule_trust_check_pending: checking(),
            ..two_repositories()
        };
        assert_eq!(shown(&view, checking_behind.clone(), cx), None);

        let in_front = AppState {
            active_repo: Some(CLONED),
            ..checking_behind
        };
        assert_eq!(shown(&view, in_front, cx), trust_dialog());
    }
}

#[gpui::test]
fn a_push_stopped_for_unpushed_submodules_opens_its_prompt(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{CommitId, RepoSpec, SubmodulePointer};
    use gitcomet_state::model::UnpushedSubmodulesPrompt;

    let repo_id = RepoId(1);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/parent".into(),
        },
    );
    repo.open = Loadable::Ready(());
    let prompt = UnpushedSubmodulesPrompt {
        generation: 1,
        repo_id,
        pointers: vec![SubmodulePointer {
            path: "fixtures/syntax_test".into(),
            commit: CommitId("c41f9e2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        }],
        push: gitcomet_state::msg::RepoCommandKind::Push,
    };
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        unpushed_submodules_prompt: Some(prompt.clone()),
        ..AppState::test_default()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        window.activate();
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx);
        });
    });
    crate::view::test_support::redraw(cx);
    let open = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert_eq!(open, Some(PopoverKind::UnpushedSubmodulesConfirm(prompt)));
    assert!(cx.debug_bounds("unpushed_submodules_push_first").is_some());
    assert!(cx.debug_bounds("unpushed_submodules_cancel").is_some());

    let anyway = cx
        .debug_bounds("unpushed_submodules_push_anyway")
        .expect("Push anyway button");
    crate::view::panels::tests::simulate_counted_click(cx, anyway.center(), 1);
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("unpushed_submodules_push_anyway").is_none());
}

#[gpui::test]
fn a_discard_stopped_by_the_submodule_guard_opens_its_prompt(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{CommitId, RepoSpec};
    use gitcomet_core::submodule_checkout::SubmoduleCheckoutRisk;
    use gitcomet_state::model::{SubmoduleCheckoutOperation, SubmoduleCheckoutPrompt};

    let repo_id = RepoId(1);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/parent".into(),
        },
    );
    repo.open = Loadable::Ready(());
    let prompt = SubmoduleCheckoutPrompt {
        generation: 1,
        repo_id,
        operation: SubmoduleCheckoutOperation::Discard {
            paths: vec!["fixtures/syntax_test".into()],
            target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
        },
        risks: vec![SubmoduleCheckoutRisk {
            path: "fixtures/syntax_test".into(),
            checked_out: CommitId("c41f9e2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
            target: CommitId("a1b2c3dbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
            has_inner_changes: true,
            unreferenced: false,
        }],
    };
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        submodule_checkout_prompt: Some(prompt.clone()),
        ..AppState::test_default()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        window.activate();
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx);
        });
    });
    crate::view::test_support::redraw(cx);
    let open = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert_eq!(open, Some(PopoverKind::SubmoduleCheckoutConfirm(prompt)));
    assert!(
        cx.debug_bounds("submodule_checkout_keep_checkout")
            .is_some()
    );
    assert!(cx.debug_bounds("submodule_checkout_cancel").is_some());

    let keep_work = cx
        .debug_bounds("submodule_checkout_keep_work")
        .expect("Stash and check out button");
    crate::view::panels::tests::simulate_counted_click(cx, keep_work.center(), 1);
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("submodule_checkout_keep_work").is_none());
}

/// Each answer row of the checkout prompt stays inside the dialog, one
/// button beside the next, at 200% zoom.
#[gpui::test]
fn the_checkout_prompt_buttons_fit_its_dialog_at_double_zoom(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{CommitId, RepoSpec};
    use gitcomet_core::submodule_checkout::SubmoduleCheckoutRisk;
    use gitcomet_state::model::{SubmoduleCheckoutOperation, SubmoduleCheckoutPrompt};

    let repo_id = RepoId(1);
    let risk = |path: &str, has_inner_changes, unreferenced| SubmoduleCheckoutRisk {
        path: path.into(),
        checked_out: CommitId("c41f9e2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        target: CommitId("a1b2c3dbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
        has_inner_changes,
        unreferenced,
    };
    let discard = SubmoduleCheckoutOperation::Discard {
        paths: vec!["fixtures/syntax_test".into()],
        target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
    };
    let variants = [
        // "Leave checkout as is" and "Stash and check out".
        (
            discard.clone(),
            vec![risk("fixtures/syntax_test", true, false)],
        ),
        // "Leave checkouts as is" and "Keep work and check out".
        (
            discard,
            vec![
                risk("fixtures/syntax_test", true, false),
                risk("vendor/lib", false, true),
            ],
        ),
        // An update: "Branch and update" alone.
        (
            SubmoduleCheckoutOperation::UpdateToRecorded {
                path: "vendor/lib".into(),
            },
            vec![risk("vendor/lib", false, true)],
        ),
    ];
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    crate::view::panels::tests::set_ui_scale_percent_for_test(cx, &view, 200);
    cx.simulate_resize(gpui::size(px(1600.), px(1000.)));
    for (generation, (operation, risks)) in variants.into_iter().enumerate() {
        let mut repo = RepoState::new_opening(
            repo_id,
            RepoSpec {
                workdir: "/parent".into(),
            },
        );
        repo.open = Loadable::Ready(());
        let has_leave = matches!(operation, SubmoduleCheckoutOperation::Discard { .. });
        let state = Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            submodule_checkout_prompt: Some(SubmoduleCheckoutPrompt {
                generation: generation as u64 + 1,
                repo_id,
                operation,
                risks,
            }),
            ..AppState::test_default()
        });
        cx.update(|window, app| {
            window.activate();
            view.update(app, |this, cx| {
                crate::view::test_support::push_test_state(this, state, cx);
            });
        });
        crate::view::test_support::redraw(cx);
        let dialog = cx.debug_bounds("app_popover").expect("the prompt is open");
        let mut buttons = vec![
            cx.debug_bounds("submodule_checkout_cancel")
                .expect("Cancel"),
        ];
        if has_leave {
            buttons.push(
                cx.debug_bounds("submodule_checkout_keep_checkout")
                    .expect("the leave answer"),
            );
        }
        buttons.push(
            cx.debug_bounds("submodule_checkout_keep_work")
                .expect("the keep-work answer"),
        );
        for button in &buttons {
            assert!(
                dialog.left() <= button.left() && button.right() <= dialog.right(),
                "variant {generation}: {button:?} leaves {dialog:?}"
            );
        }
        for pair in buttons.windows(2) {
            assert!(
                pair[0].right() <= pair[1].left(),
                "variant {generation}: {:?} overlaps {:?}",
                pair[0],
                pair[1]
            );
        }
    }
}
