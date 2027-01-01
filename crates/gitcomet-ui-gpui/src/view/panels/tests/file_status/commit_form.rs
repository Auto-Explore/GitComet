//! Commit form: message drafts, amend and merge prefills, commit dispatch.

use super::*;

/// Read the painted quad and the IME anchor independently of caret row lookup.
fn draw_and_assert_commit_end_caret(
    input: &gpui::Entity<gitcomet_ui_kit::TextInput>,
    cx: &mut gpui::VisualTestContext,
) -> usize {
    use gpui::EntityInputHandler as _;
    for _ in 0..3 {
        crate::test_support::refresh_and_draw(cx);
    }
    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let rows = input.wrap_row_counts().iter().skip(1).sum::<usize>();
            let body = input.text().find('\n').unwrap() + 1;
            let first = input.hotspot_bounds(&(body..body + 1)).unwrap();
            let expected_top = first.top() + first.size.height * (rows - 1) as f32;
            let end = input.text().encode_utf16().count();
            let origin = input.hotspot_bounds(&(0..1)).unwrap();
            let ime = input
                .bounds_for_range(end..end, origin, window, cx)
                .unwrap();
            let text = input.text();
            assert_eq!(ime.top(), expected_top, "commit IME anchor for {text:?}");
            let scale = window.scale_factor();
            let color = input.theme_for_test().colors.editor.cursor;
            let caret = window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.background == color.into()
                        && (quad.bounds.size.width.0 - scale).abs() < 0.01
                })
                .expect("commit input must paint its caret");
            let inset = (f32::from(first.size.height) - caret.bounds.size.height.0 / scale) / 2.0;
            assert!(
                (caret.bounds.origin.y.0 - (f32::from(expected_top) + inset) * scale).abs() <= 1.0,
                "commit caret for {text:?}: {:?}, expected row {}",
                caret.bounds,
                rows - 1
            );
            assert!((caret.bounds.origin.x.0 - f32::from(ime.left()) * scale).abs() <= 1.0);
            rows
        })
    })
}

#[gpui::test]
fn cached_commit_form_caret_tracks_wrapped_growth_and_shrink(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(49);
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-wrap-caret"));
    repo.status = gitcomet_state::model::Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: "staged.txt".into(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: Arc::new(Vec::new()),
        }
        .into(),
    );
    let (input, scroll) = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
        let pane = view.read(app).details_pane.read(app);
        (
            pane.commit_message_editor.read(app).input().clone(),
            pane.commit_message_scroll.clone(),
        )
    });
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    for percent in [100, 150] {
        cx.update(|window, app| {
            crate::ui_scale::set_default(app, percent);
            view.update(app, |view, cx| view.notify_font_preferences_changed(cx));
            input.update(app, |input, cx| input.set_text("S\n", cx));
            window.focus(&input.read(app).focus_handle(), app);
        });
        for _ in 0..4 {
            crate::test_support::refresh_and_draw(cx);
        }
        // The body starts three rows tall, so growth begins at the fourth row.
        let mut heights = [px(0.0); 5];
        let mut four_row_end = 0;
        let message = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        for (index, word) in message
            .split_whitespace()
            .cycle()
            .take(8 * message.split_whitespace().count())
            .enumerate()
        {
            if index > 0 {
                cx.simulate_input(" ");
            }
            cx.simulate_input(word);
            let rows = draw_and_assert_commit_end_caret(&input, cx);
            assert!(rows <= 5, "fixture must pass through each row");
            heights[rows - 1] = scroll.bounds().size.height;
            if rows == 4 {
                four_row_end = cx.update(|_, app| input.read(app).text().encode_utf16().count());
            }
            if rows == 5 {
                break;
            }
        }
        assert!(
            heights[2] == heights[0] && heights[3] > heights[2] && heights[4] > heights[3],
            "commit input must grow: {heights:?}"
        );
        cx.update(|window, app| {
            input.update(app, |input, cx| {
                let end = input.text().encode_utf16().count();
                input.replace_text_in_range(Some(four_row_end..end), "", window, cx);
            })
        });
        assert_eq!(draw_and_assert_commit_end_caret(&input, cx), 4);
        assert_eq!(scroll.bounds().size.height, heights[3]);
    }
}

#[gpui::test]
fn staged_revert_offers_its_message_to_an_empty_commit_box(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(51);
    let state_with = |message: Option<&str>, rev: u64| {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo"));
        repo.suggested_commit_message = message.map(str::to_string);
        repo.suggested_commit_message_rev = rev;
        Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            ..AppState::test_default()
        })
    };
    let commit_box_text = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let details_pane = view.read(app).details_pane.clone();
            let pane = details_pane.read(app);
            pane.commit_message_editor.read(app).text(app).to_string()
        })
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with(None, 0), cx);
        });
    });
    assert_eq!(commit_box_text(cx), "");

    let message = "Revert \"change\"\n\nThis reverts commit deadbeef.";
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with(Some(message), 1), cx);
        });
    });
    assert_eq!(commit_box_text(cx), message);

    // Repeated signing failures can suggest the same message more than once.
    // A successful retry consumes it, and the auto-filled draft clears too.
    for (text, rev, expected) in [(Some(message), 2, message), (None, 3, "")] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(this, state_with(text, rev), cx);
            });
        });
        assert_eq!(commit_box_text(cx), expected);
    }

    // A message the user is already writing is never overwritten.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("my own words", cx));
                cx.notify();
            });
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with(Some("Revert \"other\""), 4), cx);
        });
    });
    assert_eq!(commit_box_text(cx), "my own words");
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with(None, 5), cx);
        });
    });
    assert_eq!(commit_box_text(cx), "my own words");
}

#[gpui::test]
fn a_withdrawn_suggestion_clears_its_autofill_after_the_box_reshapes_it(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(52);
    let state_with = |message: Option<&str>, rev: u64| {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo"));
        repo.suggested_commit_message = message.map(str::to_string);
        repo.suggested_commit_message_rev = rev;
        Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            ..AppState::test_default()
        })
    };
    let commit_box_text = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let pane = view.read(app).details_pane.read(app);
            pane.commit_message_editor.read(app).text(app)
        })
    };

    // The summary/body split drops the trailing newline and adds the blank
    // line under the summary, so the box no longer holds Git's exact text.
    let message = "Merge branch 'x'\n# Conflicts:\n";
    for (text, rev) in [(Some(message), 1), (None, 2)] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(this, state_with(text, rev), cx);
            });
        });
    }
    assert_eq!(commit_box_text(cx), "");
}

#[gpui::test]
fn switching_active_repo_restores_commit_message_draft_per_repo(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_a = gitcomet_state::model::RepoId(41);
    let repo_b = gitcomet_state::model::RepoId(42);
    let make_state = |active_repo: gitcomet_state::model::RepoId| {
        Arc::new(AppState {
            repos: vec![
                opening_repo_state(repo_a, Path::new("/tmp/repo-a")),
                opening_repo_state(repo_b, Path::new("/tmp/repo-b")),
            ],
            active_repo: Some(active_repo),
            ..AppState::test_default()
        })
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let next_state = make_state(repo_a);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("draft message", cx));
                cx.notify();
            });
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let next_state = make_state(repo_b);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let pane = details_pane.read(app);
        assert_eq!(pane.commit_message_editor.read(app).text(app), "");
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("repo-b draft", cx));
                cx.notify();
            });
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let next_state = make_state(repo_a);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let pane = details_pane.read(app);
        assert_eq!(
            pane.commit_message_editor.read(app).text(app),
            "draft message"
        );
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let next_state = make_state(repo_b);
            push_test_state(this, Arc::clone(&next_state), cx);
        });
    });

    cx.update(|_window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let pane = details_pane.read(app);
        assert_eq!(
            pane.commit_message_editor.read(app).text(app),
            "repo-b draft"
        );
    });
}

#[gpui::test]
fn merge_start_prefills_default_commit_message(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(43);
    let make_state = |merge_message: Option<&str>| {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-merge"));
        repo.merge_commit_message = gitcomet_state::model::Loadable::Ready(
            merge_message.map(std::string::ToString::to_string),
        );
        repo.merge_message_rev = u64::from(merge_message.is_some());
        app_state_with_repo(repo, repo_id)
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, make_state(None), cx);
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("draft message", cx));
                cx.notify();
            });
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, make_state(Some("Merge branch 'feature'")), cx);
        });
    });

    cx.update(|_window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let pane = details_pane.read(app);
        assert_eq!(
            pane.commit_message_editor.read(app).text(app),
            "Merge branch 'feature'"
        );
    });
}

fn state_with_recent_commit_message(
    repo_id: gitcomet_state::model::RepoId,
    workdir: &str,
    recent: gitcomet_state::model::Loadable<Arc<Vec<gitcomet_core::domain::RecentCommitMessage>>>,
) -> Arc<AppState> {
    let mut repo = opening_repo_state(repo_id, Path::new(workdir));
    repo.detached_head_commit = Some(gitcomet_core::domain::CommitId("commit0".into()));
    repo.recent_commit_messages_rev = u64::from(!matches!(
        recent,
        gitcomet_state::model::Loadable::NotLoaded
    ));
    repo.recent_commit_messages = recent;
    app_state_with_repo(repo, repo_id)
}

fn recent_messages(
    messages: &[&str],
) -> gitcomet_state::model::Loadable<Arc<Vec<gitcomet_core::domain::RecentCommitMessage>>> {
    gitcomet_state::model::Loadable::Ready(Arc::new(
        messages
            .iter()
            .enumerate()
            .map(|(ix, message)| gitcomet_core::domain::RecentCommitMessage {
                id: gitcomet_core::domain::CommitId(format!("commit{ix}").into()),
                summary: (*message).into(),
                message: (*message).to_string(),
            })
            .collect(),
    ))
}

#[gpui::test]
fn amend_prefills_commit_message_from_previous_commit_when_empty(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(50);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                state_with_recent_commit_message(
                    repo_id,
                    "/tmp/repo-amend-prefill",
                    recent_messages(&["previous subject\n\nbody"]),
                ),
                cx,
            );
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.toggle_commit_amend(cx);
            });
        });
    });

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.clone();
        assert_eq!(
            pane.read(app).commit_message_editor.read(app).text(app),
            "previous subject\n\nbody"
        );
    });
}

#[gpui::test]
fn amend_replaces_the_draft_with_head_message_until_turned_off(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(51);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                state_with_recent_commit_message(
                    repo_id,
                    "/tmp/repo-amend-replaces-draft",
                    recent_messages(&["previous subject"]),
                ),
                cx,
            );
        });
    });

    let message = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let pane = view.read(app).details_pane.clone();
            pane.read(app).commit_message_editor.read(app).text(app)
        })
    };
    let toggle = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.details_pane
                    .update(cx, |pane, cx| pane.toggle_commit_amend(cx));
            });
        });
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("draft message", cx));
            });
        });
    });

    toggle(cx);
    assert_eq!(message(cx), "previous subject");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("edited amend", cx));
            });
        });
    });
    toggle(cx);
    assert_eq!(message(cx), "draft message");
}

#[gpui::test]
fn amend_leaves_the_box_empty_when_head_has_no_recent_message(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(53);
    let mut state = state_with_recent_commit_message(
        repo_id,
        "/tmp/repo-amend-other-head",
        recent_messages(&["older subject"]),
    );
    Arc::make_mut(&mut state).repos[0].detached_head_commit =
        Some(gitcomet_core::domain::CommitId("blank-message-head".into()));
    cx.update(|_window, app| {
        view.update(app, |this, cx| push_test_state(this, state, cx));
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, cx| pane.toggle_commit_amend(cx));
        });
    });

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.clone();
        assert_eq!(pane.read(app).commit_message_editor.read(app).text(app), "");
    });
}

#[gpui::test]
fn amend_asks_the_store_for_head_message(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    let repo_id = gitcomet_state::model::RepoId(54);
    let mut state = state_with_recent_commit_message(
        repo_id,
        "/tmp/repo-amend-loads-messages",
        gitcomet_state::model::Loadable::NotLoaded,
    );
    Arc::make_mut(&mut state).repos[0].open = gitcomet_state::model::Loadable::Ready(());
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store.clone(), events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| push_test_state(this, state, cx));
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, cx| pane.toggle_commit_amend(cx));
        });
    });
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();

    assert!(!matches!(
        store.snapshot().repos[0].recent_commit_messages,
        gitcomet_state::model::Loadable::NotLoaded
    ));
}

#[gpui::test]
fn amend_prefills_commit_message_once_recent_messages_load(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(52);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                state_with_recent_commit_message(
                    repo_id,
                    "/tmp/repo-amend-deferred",
                    gitcomet_state::model::Loadable::NotLoaded,
                ),
                cx,
            );
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.toggle_commit_amend(cx);
            });
        });
    });

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.clone();
        assert_eq!(pane.read(app).commit_message_editor.read(app).text(app), "");
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                state_with_recent_commit_message(
                    repo_id,
                    "/tmp/repo-amend-deferred",
                    recent_messages(&["deferred subject"]),
                ),
                cx,
            );
        });
    });

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.clone();
        assert_eq!(
            pane.read(app).commit_message_editor.read(app).text(app),
            "deferred subject"
        );
    });
}

#[gpui::test]
fn commit_message_focus_after_initial_draw_accepts_typed_input(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = gitcomet_state::model::RepoId(44);
    let make_state = || {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-message-focus"));
        repo.status = gitcomet_state::model::Loadable::Ready(
            gitcomet_core::domain::RepoStatus {
                staged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                    path: std::path::PathBuf::from("staged.txt"),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                }]),
                unstaged: std::sync::Arc::new(Vec::new()),
            }
            .into(),
        );
        app_state_with_repo(repo, repo_id)
    };

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, make_state(), cx);
        });
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                let focus = pane.commit_message_editor.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
        });
        let _ = window.draw(app);
    });

    cx.simulate_input("x");

    let text = cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app)
            .details_pane
            .read(app)
            .commit_message_editor
            .read(app)
            .text(app)
            .to_string()
    });
    assert_eq!(text, "x");
}

#[gpui::test]
fn commit_click_dispatches_after_state_update_without_intermediate_redraw(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(44);
    let make_state = |staged_count: usize, local_actions_in_flight: u32| {
        let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-click"));
        repo.status = gitcomet_state::model::Loadable::Ready(
            gitcomet_core::domain::RepoStatus {
                staged: std::sync::Arc::new(
                    (0..staged_count)
                        .map(|ix| gitcomet_core::domain::FileStatus {
                            path: std::path::PathBuf::from(format!("staged-{ix}.txt")),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            conflict: None,
                            submodule: None,
                        })
                        .collect(),
                ),
                unstaged: std::sync::Arc::new(Vec::new()),
            }
            .into(),
        );
        repo.local_actions_in_flight = local_actions_in_flight;
        app_state_with_repo(repo, repo_id)
    };

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, make_state(0, 0), cx);
        });
        let _ = window.draw(app);
    });

    let commit_center = cx
        .debug_bounds("commit_button")
        .expect("expected commit button bounds")
        .center();

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, make_state(1, 0), cx);
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text("hello", cx));
                cx.notify();
            });
        });
    });

    let ops_rev_before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    cx.simulate_mouse_move(commit_center, None, Modifiers::default());
    cx.simulate_event(MouseDownEvent {
        position: commit_center,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: commit_center,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
    });

    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id) > ops_rev_before,
        "expected first click to execute the commit handler and dispatch a commit"
    );
}

#[gpui::test]
fn commit_box_grows_in_the_frame_that_wraps_its_text(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(50);
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-grows-same-frame"));
    repo.status = gitcomet_state::model::Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: "staged.txt".into(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: Arc::new(Vec::new()),
        }
        .into(),
    );
    let (input, scroll) = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
        let pane = view.read(app).details_pane.read(app);
        (
            pane.commit_message_editor.read(app).input().clone(),
            pane.commit_message_scroll.clone(),
        )
    });
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    cx.update(|window, app| {
        input.update(app, |input, cx| input.set_text("S\n", cx));
        window.focus(&input.read(app).focus_handle(), app);
    });
    for _ in 0..4 {
        crate::test_support::refresh_and_draw(cx);
    }

    cx.simulate_input("alpha");
    let rows_and_height = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let rows = input
                .read(app)
                .wrap_row_counts()
                .iter()
                .skip(1)
                .sum::<usize>();
            (rows, scroll.bounds().size.height)
        })
    };
    // The body is three rows tall at rest and grows from the fourth row.
    const MIN_ROWS: usize = 3;
    let (rows, min_height) = rows_and_height(cx);
    assert_eq!(rows, 1);
    let line_height =
        cx.update(|_window, app| input.read(app).hotspot_bounds(&(0..1)).unwrap().size.height);
    let assert_box_fits = |cx: &mut gpui::VisualTestContext, context: &str| {
        let (rows, height) = rows_and_height(cx);
        let expected = min_height + line_height * rows.saturating_sub(MIN_ROWS) as f32;
        assert!(
            (height - expected).abs() <= px(0.5),
            "{context}: {rows} rows painted into a {height:?} box, expected {expected:?}"
        );
        rows
    };

    let mut max_rows = 1;
    let typed = " beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi";
    for character in typed.chars().cycle().take(4 * typed.len()) {
        cx.simulate_input(&character.to_string());
        max_rows = max_rows.max(assert_box_fits(cx, &format!("after typing {character:?}")));
        if max_rows == MIN_ROWS + 2 {
            break;
        }
    }
    assert_eq!(max_rows, MIN_ROWS + 2, "fixture must grow past the minimum");

    cx.update(|window, app| {
        input.update(app, |input, cx| {
            let end = input.text().encode_utf16().count();
            input.replace_text_in_range(
                Some(0..end),
                "Subject\n\nA pasted body paragraph that is long enough to wrap onto more than \
                 one row of the commit box\n\nA second paragraph so the paste grows the box \
                 past its resting height",
                window,
                cx,
            );
        })
    });
    let rows = assert_box_fits(cx, "after pasting");
    assert!(
        rows > MIN_ROWS,
        "fixture must wrap the pasted body: {rows} rows"
    );
}

/// Typing into the focused commit box re-renders the details pane only. The
/// bottom bar and the toast host paint after it, so a cached mount replays
/// their paint after the focused input's handler slot on every keystroke.
/// That replay panicked inside gpui's `reuse_paint` until gpui-ce took zed's
/// fix (#50665: the frame's input handler was popped, shortening the list
/// the cached ranges index), which is why both used to mount uncached and
/// re-rendered on every frame.
#[gpui::test]
fn typing_in_the_commit_box_replays_the_cached_bottom_bar_and_toasts(
    cx: &mut gpui::TestAppContext,
) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(45);
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-cached-chrome-typing"));
    repo.status = gitcomet_state::model::Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: std::path::PathBuf::from("staged.txt"),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: std::sync::Arc::new(Vec::new()),
        }
        .into(),
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            this.toast_host.update(cx, |host, cx| {
                host.push_toast(
                    components::ToastKind::Warning,
                    "a toast stays open while typing".into(),
                    cx,
                )
            });
        });
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                let focus = pane.commit_message_editor.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
        });
        let _ = window.draw(app);
    });
    // Let the toast's fade-in finish: an animation renders its view per frame.
    for _ in 0..10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    let renders = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let root = view.read(app);
            (
                root.bottom_status_bar.read(app).render_count,
                root.toast_host.read(app).render_count,
            )
        })
    };
    // The first character refreshes the whole window once (no notify reaches
    // either view; the commit form changes with an empty message). Measure the
    // keystrokes after it.
    cx.simulate_input("h");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let before = renders(cx);

    cx.simulate_input("ello");

    let text = cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app)
            .details_pane
            .read(app)
            .commit_message_editor
            .read(app)
            .text(app)
            .to_string()
    });
    assert_eq!(text, "hello");
    assert_eq!(
        cx.update(|_window, app| view.read(app).toast_host.read(app).toast_count_for_tests()),
        1
    );
    assert_eq!(
        renders(cx),
        before,
        "typing re-rendered the bottom bar or the toast host"
    );
}

/// The bar draws the pane toggles from the root's collapse flags, so a cached
/// bar must be told when they change.
#[gpui::test]
fn collapsing_a_pane_rerenders_the_cached_bottom_bar(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(46);
    let repo = opening_repo_state(repo_id, Path::new("/tmp/repo-cached-bottom-bar-toggles"));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
        let _ = window.draw(app);
    });
    let renders = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| view.read(app).bottom_status_bar.read(app).render_count)
    };
    for collapse in [
        |view: &mut super::super::super::GitCometView,
         cx: &mut gpui::Context<super::super::super::GitCometView>| {
            view.set_sidebar_collapsed(true, cx)
        },
        |view: &mut super::super::super::GitCometView,
         cx: &mut gpui::Context<super::super::super::GitCometView>| {
            view.set_details_collapsed(true, cx)
        },
    ] {
        let before = renders(cx);
        cx.update(|window, app| {
            view.update(app, collapse);
            let _ = window.draw(app);
        });
        assert!(
            renders(cx) > before,
            "the bottom bar must redraw its pane toggles ({before} renders before)"
        );
    }
}

/// The bar rounds its bottom corners by the frame's tiling, which it reads
/// at render, so a cached bar must be told when the decorations change.
#[gpui::test]
fn a_tiling_change_rerenders_the_cached_bottom_bar(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(47);
    let repo = opening_repo_state(repo_id, Path::new("/tmp/repo-cached-bottom-bar-tiling"));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
        let _ = window.draw(app);
    });
    let renders = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| view.read(app).bottom_status_bar.read(app).render_count)
    };
    let before = renders(cx);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            // The test window reports server decorations; the compositor
            // tiled the window's bottom edge at the same size.
            view.sync_frame_decorations(
                gpui::Decorations::Client {
                    tiling: gpui::Tiling {
                        bottom: true,
                        ..Default::default()
                    },
                },
                cx,
            );
        });
        let _ = window.draw(app);
    });
    assert!(
        renders(cx) > before,
        "the bottom bar must redraw its corners ({before} renders before)"
    );
}

/// A held drag selection past the commit box scrolls it. Cached views on: the
/// autoscroll only notifies the input, and the cached details pane around it
/// must still re-lay out its scroll container.
#[gpui::test]
fn holding_a_drag_selection_past_the_commit_box_scrolls_it(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(48);
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-box-drag-scroll"));
    repo.status = gitcomet_state::model::Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: std::path::PathBuf::from("staged.txt"),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: std::sync::Arc::new(Vec::new()),
        }
        .into(),
    );
    let message: String = (0..40)
        .map(|ix| format!("commit message line {ix}\n"))
        .collect();
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.run_until_parked();
    draw(cx);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |editor, cx| editor.set_text(&message, cx));
                let input = pane.commit_message_editor.read(cx).input().clone();
                input.update(cx, |input, cx| input.set_caret(0, cx));
                let focus = input.read(cx).focus_handle();
                window.focus(&focus, cx);
            });
        });
    });
    cx.run_until_parked();
    for _ in 0..3 {
        draw(cx);
    }
    let scroll = cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .commit_message_scroll
            .clone()
    });
    let viewport = scroll.bounds();
    assert!(
        scroll.max_offset().y > px(0.0),
        "the message overflows the box"
    );

    let at = point(viewport.left() + px(20.0), viewport.top() + px(12.0));
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    draw(cx);
    let below = point(at.x, viewport.bottom() + px(20.0));
    cx.simulate_mouse_move(below, Some(MouseButton::Left), Modifiers::default());
    draw(cx);
    for _ in 0..10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        draw(cx);
    }
    assert!(
        scroll.offset().y < px(0.0),
        "held below, the commit box scrolls"
    );
    let selected = cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .commit_message_editor
            .read(app)
            .input()
            .read(app)
            .selected_range()
    });
    assert!(!selected.is_empty(), "and the drag selects");
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
}

type CommitView = gpui::Entity<super::super::super::GitCometView>;

fn staged_repo(id: u64) -> gitcomet_state::model::RepoState {
    let mut repo = opening_repo_state(
        gitcomet_state::model::RepoId(id),
        Path::new(&format!("/tmp/repo-commit-result-{id}")),
    );
    repo.status = gitcomet_state::model::Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: "staged.txt".into(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: Arc::new(Vec::new()),
        }
        .into(),
    );
    repo
}

/// The repo with one more command result, as the store reports it.
fn with_command_result(
    repo: &gitcomet_state::model::RepoState,
    command: &str,
    ok: bool,
) -> gitcomet_state::model::RepoState {
    let mut repo = repo.clone();
    repo.feedback_mut()
        .push_command_result(gitcomet_state::model::CommandLogEntry {
            kind: gitcomet_state::model::CommandLogKind::Other,
            time: std::time::UNIX_EPOCH,
            ok,
            command: command.to_string(),
            summary: format!("{command}: test"),
            stdout: "".into(),
            stderr: "".into(),
            announce_success: true,
            handled_by_prompt: false,
            failure_id: None,
            hook_operation_id: None,
            source: gitcomet_state::model::CommandSource::User,
        });
    repo
}

fn two_repo_state(
    a: gitcomet_state::model::RepoState,
    b: gitcomet_state::model::RepoState,
    active: gitcomet_state::model::RepoId,
) -> Arc<AppState> {
    Arc::new(AppState {
        repos: vec![a, b],
        active_repo: Some(active),
        ..AppState::test_default()
    })
}

/// A window on `state` with the commit box focused.
fn commit_box_window(cx: &mut gpui::VisualTestContext, view: &CommitView, state: Arc<AppState>) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state, cx);
            this.details_pane.update(cx, |pane, cx| {
                let focus = pane.commit_message_editor.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
        });
        let _ = window.draw(app);
    });
}

fn set_commit_box_text(cx: &mut gpui::VisualTestContext, view: &CommitView, text: &str) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_message_editor
                    .update(cx, |input, cx| input.set_text(text, cx));
            });
        });
    });
}

fn commit_box_text_of(cx: &mut gpui::VisualTestContext, view: &CommitView) -> String {
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_message_editor.read(app).text(app).to_string()
    })
}

fn submit_commit_box(cx: &mut gpui::VisualTestContext, view: &CommitView) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                assert!(pane.handle_commit_submit_shortcut(false, window, cx));
            });
        });
    });
}

fn sync_store(cx: &mut gpui::VisualTestContext, view: &CommitView) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
    });
    cx.run_until_parked();
}

/// The store's failure snapshot drops the staged status; the user stages again.
fn restage(cx: &mut gpui::VisualTestContext, view: &CommitView, id: u64) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo_id = gitcomet_state::model::RepoId(id);
            push_test_state(this, app_state_with_repo(staged_repo(id), repo_id), cx);
        });
    });
    cx.run_until_parked();
}

fn new_commit_view(cx: &mut gpui::TestAppContext) -> (CommitView, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    cx.add_window_view(|window, cx| {
        window.activate();
        super::super::super::GitCometView::new(store, events, None, window, cx)
    })
}

#[gpui::test]
fn failed_commit_keeps_commit_message(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(61);
    commit_box_window(cx, &view, app_state_with_repo(staged_repo(61), repo_id));
    set_commit_box_text(cx, &view, "fix the lint");

    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    submit_commit_box(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    let after_first = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    assert!(
        after_first > before,
        "expected the first submit to dispatch"
    );
    sync_store(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "fix the lint");
    restage(cx, &view, 61);
    let after_first = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);

    submit_commit_box(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id) > after_first,
        "expected a submit after the failure to dispatch again"
    );
}

#[gpui::test]
fn successful_commit_clears_commit_message(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(62);
    let repo = staged_repo(62);
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), repo_id));
    set_commit_box_text(cx, &view, "ship it");
    submit_commit_box(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "ship it");

    let done = with_command_result(&repo, "Commit", true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(done, repo_id), cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(commit_box_text_of(cx, &view), "");
}

/// A staged repo whose HEAD message has loaded as "head subject".
fn amendable_repo(id: u64) -> gitcomet_state::model::RepoState {
    let mut repo = staged_repo(id);
    repo.detached_head_commit = Some(gitcomet_core::domain::CommitId("commit0".into()));
    repo.recent_commit_messages_rev = 1;
    repo.recent_commit_messages = recent_messages(&["head subject"]);
    repo
}

fn toggle_amend(cx: &mut gpui::VisualTestContext, view: &CommitView) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, cx| pane.toggle_commit_amend(cx));
        });
    });
}

#[gpui::test]
fn successful_amend_brings_back_the_pre_amend_draft(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(68);
    let repo = amendable_repo(68);
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), repo_id));
    set_commit_box_text(cx, &view, "next feature");
    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");
    submit_commit_box(cx, &view);

    let done = with_command_result(&repo, "Amend", true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(done, repo_id), cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(commit_box_text_of(cx, &view), "next feature");
    assert!(!cx.update(|_window, app| view.read(app).details_pane.read(app).commit_amend_enabled));
}

#[gpui::test]
fn amend_message_edited_during_the_amend_stays_with_amend_on(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(71);
    let repo = amendable_repo(71);
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), repo_id));
    set_commit_box_text(cx, &view, "next feature");
    toggle_amend(cx, &view);
    submit_commit_box(cx, &view);
    set_commit_box_text(cx, &view, "head subject, reworded");

    let done = with_command_result(&repo, "Amend", true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(done, repo_id), cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(commit_box_text_of(cx, &view), "head subject, reworded");
    assert!(cx.update(|_window, app| view.read(app).details_pane.read(app).commit_amend_enabled));

    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "next feature");
}

#[gpui::test]
fn amend_cannot_turn_on_while_a_commit_runs(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::hover_tooltip;

    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(72);
    commit_box_window(cx, &view, app_state_with_repo(amendable_repo(72), repo_id));
    set_commit_box_text(cx, &view, "foo");
    submit_commit_box(cx, &view);
    cx.run_until_parked();

    toggle_amend(cx, &view);

    assert_eq!(commit_box_text_of(cx, &view), "foo");
    assert!(!cx.update(|_window, app| view.read(app).details_pane.read(app).commit_amend_enabled));
    assert_eq!(
        hover_tooltip(cx, "commit_amend_toggle").as_deref(),
        Some("Wait for the current commit to finish.")
    );
}

#[gpui::test]
fn amend_can_only_be_turned_off_during_a_cherry_pick(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::hover_tooltip;
    use gitcomet_core::services::SequencerState;
    use gitcomet_state::model::Loadable;

    let (view, cx) = new_commit_view(cx);
    let mut repo = amendable_repo(73);
    let id = repo.id;
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), id));
    set_commit_box_text(cx, &view, "resolution");
    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");

    repo.sequencer_state = Loadable::Ready(SequencerState::CherryPick);
    repo.rebase_in_progress = Loadable::Ready(true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, id), cx);
        });
    });
    cx.run_until_parked();

    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "resolution");
    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "resolution");
    assert_eq!(
        hover_tooltip(cx, "commit_amend_toggle").as_deref(),
        Some("Finish the cherry-pick before amending a commit.")
    );
    submit_commit_box(cx, &view);
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert!(!pane.pending_commits[&id].amend);
    });
}

#[gpui::test]
fn switching_repo_while_amending_keeps_the_pre_amend_draft(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (repo_a_id, repo_b_id) = (
        gitcomet_state::model::RepoId(69),
        gitcomet_state::model::RepoId(70),
    );
    let (repo_a, repo_b) = (amendable_repo(69), staged_repo(70));
    let show = |cx: &mut gpui::VisualTestContext, active| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(
                    this,
                    two_repo_state(repo_a.clone(), repo_b.clone(), active),
                    cx,
                );
            });
        });
    };
    commit_box_window(
        cx,
        &view,
        two_repo_state(repo_a.clone(), repo_b.clone(), repo_a_id),
    );
    set_commit_box_text(cx, &view, "draft a");
    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");

    show(cx, repo_b_id);
    show(cx, repo_a_id);

    assert_eq!(commit_box_text_of(cx, &view), "draft a");
}

#[gpui::test]
fn commit_message_edited_during_commit_survives_success(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(63);
    let repo = staged_repo(63);
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), repo_id));
    set_commit_box_text(cx, &view, "ship it");
    submit_commit_box(cx, &view);
    set_commit_box_text(cx, &view, "ship it, and then more");

    let done = with_command_result(&repo, "Commit", true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(done, repo_id), cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(commit_box_text_of(cx, &view), "ship it, and then more");
}

#[gpui::test]
fn commit_buttons_explain_disabled_states_and_restore_shortcuts(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::hover_tooltip;

    let (view, cx) = new_commit_view(cx);
    let id = RepoId(64);
    commit_box_window(cx, &view, app_state_with_repo(staged_repo(64), id));
    for button in ["commit_button", "commit_and_push_button"] {
        assert_eq!(
            hover_tooltip(cx, button).as_deref(),
            Some("Enter a commit message.")
        );
    }
    set_commit_box_text(cx, &view, "Ready to commit");
    cx.run_until_parked();
    let shortcut = crate::kit::components::secondary_shortcut("Enter");
    assert_eq!(
        hover_tooltip(cx, "commit_button"),
        Some(format!("Commit staged changes ({shortcut})").into())
    );
    let mut repo = staged_repo(64);
    repo.commit_in_flight = 1;
    commit_box_window(cx, &view, app_state_with_repo(repo, id));
    assert_eq!(
        hover_tooltip(cx, "commit_and_push_button").as_deref(),
        Some("Wait for the current commit to finish.")
    );
}

#[gpui::test]
fn failed_amend_keeps_commit_message_and_amend_toggle(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(64);
    commit_box_window(cx, &view, app_state_with_repo(staged_repo(64), repo_id));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, cx| pane.toggle_commit_amend(cx));
        });
    });
    set_commit_box_text(cx, &view, "amend me");

    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    submit_commit_box(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id) > before,
        "expected the amend to dispatch"
    );
    sync_store(cx, &view);

    assert_eq!(commit_box_text_of(cx, &view), "amend me");
    assert!(cx.update(|_window, app| view.read(app).details_pane.read(app).commit_amend_enabled));
}

#[gpui::test]
fn second_submit_while_commit_pending_is_refused(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(65);
    commit_box_window(cx, &view, app_state_with_repo(staged_repo(65), repo_id));
    set_commit_box_text(cx, &view, "once");

    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    submit_commit_box(cx, &view);
    submit_commit_box(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    let double = crate::view::test_support::repo_ops_rev(&view, cx, repo_id) - before;

    // The failure settles the first commit; one plain submit shows the cost of one dispatch.
    sync_store(cx, &view);
    restage(cx, &view, 65);
    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    submit_commit_box(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    let single = crate::view::test_support::repo_ops_rev(&view, cx, repo_id) - before;

    assert!(single > 0);
    assert_eq!(double, single, "the second submit must not dispatch");
}

#[gpui::test]
fn background_repo_commit_success_drops_its_draft(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_a_id = gitcomet_state::model::RepoId(66);
    let repo_b_id = gitcomet_state::model::RepoId(67);
    let (repo_a, repo_b) = (staged_repo(66), staged_repo(67));
    commit_box_window(
        cx,
        &view,
        two_repo_state(repo_a.clone(), repo_b.clone(), repo_a_id),
    );
    set_commit_box_text(cx, &view, "background ship");
    submit_commit_box(cx, &view);

    let push = |cx: &mut gpui::VisualTestContext, state: Arc<AppState>| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| push_test_state(this, state, cx));
        });
        cx.run_until_parked();
    };
    push(
        cx,
        two_repo_state(repo_a.clone(), repo_b.clone(), repo_b_id),
    );
    let done = with_command_result(&repo_a, "Commit", true);
    push(cx, two_repo_state(done.clone(), repo_b.clone(), repo_b_id));
    let mut acknowledged = done;
    acknowledged.feedback_mut().acknowledge(0, 1);
    push(
        cx,
        two_repo_state(acknowledged.clone(), repo_b.clone(), repo_b_id),
    );
    push(cx, two_repo_state(acknowledged, repo_b, repo_a_id));

    assert_eq!(commit_box_text_of(cx, &view), "");
}

/// Each commit action is drawn as a framed rectangle; a click anywhere inside
/// that frame has to land on the button.
#[gpui::test]
fn commit_buttons_fill_their_frames(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(staged_repo(45), RepoId(45)), cx);
        });
        let _ = window.draw(app);
    });

    for (button, frame) in [
        ("commit_button", "commit_button_frame"),
        ("commit_and_push_button", "commit_and_push_button_frame"),
    ] {
        let button_bounds = cx.debug_bounds(button).expect(button);
        let frame_bounds = cx.debug_bounds(frame).expect(frame);
        // The frame's 1px border sits outside the button on each side.
        assert!(
            (frame_bounds.size.width - button_bounds.size.width).abs() <= px(2.0),
            "{button} is {:?} wide inside a {:?} frame",
            button_bounds.size.width,
            frame_bounds.size.width
        );
    }
}

#[gpui::test]
fn commit_message_editors_use_the_editor_font(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        for (name, input) in [
            ("commit", pane.commit_message_editor.read(app).input()),
            (
                "reword",
                pane.commit_reword_message_editor.read(app).input(),
            ),
        ] {
            assert_eq!(
                input.read(app).font(),
                gitcomet_ui_kit::TextInputFont::Editor,
                "{name} input"
            );
        }
        assert_eq!(
            pane.commit_details_message_input.read(app).font(),
            gitcomet_ui_kit::TextInputFont::Monospace
        );
    });
}

/// A staged repo whose first-level submodule `vendor/lib` has uncommitted
/// changes, which a commit in it would leave behind.
fn staged_repo_with_dirty_submodule(id: u64) -> gitcomet_state::model::RepoState {
    let mut repo = staged_repo(id);
    let head = gitcomet_core::domain::CommitId("a".repeat(40).into());
    let lib = gitcomet_core::domain::Submodule {
        path: "vendor/lib".into(),
        recorded_head: head.clone(),
        checked_out_head: Some(head),
        status: gitcomet_core::domain::SubmoduleStatus::UpToDate,
        branch: None,
        url: None,
        nested: false,
        sync: Some(gitcomet_core::domain::SubmoduleSync {
            drift: Some(gitcomet_core::domain::SubmoduleDrift::default()),
            has_inner_changes: true,
        }),
    };
    repo.submodules = gitcomet_state::model::Loadable::Ready(Arc::new(vec![lib]));
    repo
}

/// The leave-behind prompt the window shows, once it has drawn.
fn leave_behind_prompt(
    cx: &mut gpui::VisualTestContext,
    view: &CommitView,
) -> Option<crate::view::SubmoduleLeaveBehindPrompt> {
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    cx.update(
        |_window, app| match crate::view::test_support::popover_kind(view.read(app), app) {
            Some(PopoverKind::SubmoduleLeaveBehindConfirm(prompt)) => Some(prompt),
            _ => None,
        },
    )
}

fn click_leave_behind_answer(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} to be drawn"))
        .center();
    crate::view::panels::tests::simulate_counted_click(cx, center, 1);
    cx.run_until_parked();
}

/// Cmd/Ctrl+Enter runs inside the root view's update, so the question about
/// the dirty submodule reaches the root only once that update is over.
#[gpui::test]
fn commit_shortcut_with_a_dirty_submodule_asks_first(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(68);
    commit_box_window(
        cx,
        &view,
        app_state_with_repo(staged_repo_with_dirty_submodule(68), repo_id),
    );
    set_commit_box_text(cx, &view, "ship it\n\nbody");
    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);

    submit_commit_box(cx, &view);
    let prompt = leave_behind_prompt(cx, &view).expect("the commit asks about vendor/lib first");
    assert_eq!(prompt.repo_id, repo_id);
    assert_eq!(
        prompt.submodules,
        vec![std::path::PathBuf::from("vendor/lib")]
    );
    assert_eq!(prompt.subject, "ship it");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id),
        before,
        "nothing is committed before the answer"
    );

    // The answers fit the dialog: a click past its edge would dismiss it.
    let dialog = cx.debug_bounds("app_popover").expect("the prompt is open");
    for answer in [
        "submodule_leave_behind_cancel",
        "submodule_leave_behind_commit",
        "submodule_leave_behind_shelve",
    ] {
        let button = cx.debug_bounds(answer).expect(answer);
        assert!(
            dialog.left() <= button.left() && button.right() <= dialog.right(),
            "{answer} {button:?} leaves {dialog:?}"
        );
    }

    click_leave_behind_answer(cx, "submodule_leave_behind_shelve");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_ne!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id),
        before,
        "Shelve and commit commits"
    );
}

/// An amend records no new commit to leave changes behind from.
#[gpui::test]
fn an_amend_with_a_dirty_submodule_does_not_ask(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let repo_id = gitcomet_state::model::RepoId(71);
    commit_box_window(
        cx,
        &view,
        app_state_with_repo(staged_repo_with_dirty_submodule(71), repo_id),
    );
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, _| pane.commit_amend_enabled = true);
        });
    });
    set_commit_box_text(cx, &view, "fixup");
    let before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    submit_commit_box(cx, &view);
    assert!(leave_behind_prompt(cx, &view).is_none());
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_ne!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id),
        before,
        "the amend runs at once"
    );
}

/// The answer was about the commit of the tab that asked: switching tabs
/// while the prompt is open must not commit the other tab's box.
#[gpui::test]
fn leave_behind_prompt_ignores_a_tab_switched_to_while_open(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let asking_id = gitcomet_state::model::RepoId(69);
    let other_id = gitcomet_state::model::RepoId(70);
    let (asking, other) = (staged_repo_with_dirty_submodule(69), staged_repo(70));
    commit_box_window(
        cx,
        &view,
        two_repo_state(asking.clone(), other.clone(), asking_id),
    );
    set_commit_box_text(cx, &view, "ship the parent");
    submit_commit_box(cx, &view);
    assert!(leave_behind_prompt(cx, &view).is_some());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, two_repo_state(asking, other, other_id), cx);
        });
    });
    cx.run_until_parked();
    set_commit_box_text(cx, &view, "ship the other one");
    assert!(
        leave_behind_prompt(cx, &view).is_some(),
        "the prompt stays open across the switch"
    );
    crate::view::test_support::drain_store_worker(&view, cx);
    let before = (
        crate::view::test_support::repo_ops_rev(&view, cx, asking_id),
        crate::view::test_support::repo_ops_rev(&view, cx, other_id),
    );

    click_leave_behind_answer(cx, "submodule_leave_behind_commit");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(
        (
            crate::view::test_support::repo_ops_rev(&view, cx, asking_id),
            crate::view::test_support::repo_ops_rev(&view, cx, other_id),
        ),
        before,
        "neither tab commits"
    );
    assert_eq!(commit_box_text_of(cx, &view), "ship the other one");
}

const LINKED_PARENT: gitcomet_state::model::RepoId = gitcomet_state::model::RepoId(81);
const LINKED_CHILD: gitcomet_state::model::RepoId = gitcomet_state::model::RepoId(82);

/// `app` records `lib` at `vendor/lib` and has one other file staged; `lib`
/// is open in a tab of its own with a staged change.
fn linked_repos() -> (
    gitcomet_state::model::RepoState,
    gitcomet_state::model::RepoState,
) {
    let mut parent = staged_repo(LINKED_PARENT.0);
    parent.spec.workdir = "/tmp/linked/app".into();
    let head = gitcomet_core::domain::CommitId("c41f9e2".repeat(6)[..40].to_string().into());
    parent.submodules =
        gitcomet_state::model::Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Submodule {
            path: "vendor/lib".into(),
            recorded_head: head.clone(),
            checked_out_head: Some(head),
            status: gitcomet_core::domain::SubmoduleStatus::UpToDate,
            branch: None,
            url: None,
            nested: false,
            sync: None,
        }]));
    let mut child = staged_repo(LINKED_CHILD.0);
    child.spec.workdir = "/tmp/linked/app/vendor/lib".into();
    child.superprojects = vec![std::path::PathBuf::from("/tmp/linked/app")].into();
    (parent, child)
}

fn linked_state(active: gitcomet_state::model::RepoId) -> Arc<AppState> {
    let (parent, child) = linked_repos();
    two_repo_state(parent, child, active)
}

fn parent_message_input_of(
    cx: &mut gpui::VisualTestContext,
    view: &CommitView,
) -> (String, String) {
    cx.update(|_window, app| {
        let input = view
            .read(app)
            .details_pane
            .read(app)
            .parent_message
            .input
            .read(app);
        (input.text().to_string(), input.placeholder().to_string())
    })
}

fn set_parent_message(cx: &mut gpui::VisualTestContext, view: &CommitView, text: &str) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.parent_message
                    .input
                    .update(cx, |input, cx| input.set_text(text.to_string(), cx));
            });
        });
    });
}

fn push_state(cx: &mut gpui::VisualTestContext, view: &CommitView, state: Arc<AppState>) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| push_test_state(this, state, cx));
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
}

fn store_notices(cx: &mut gpui::VisualTestContext, view: &CommitView) -> Vec<String> {
    crate::view::test_support::drain_store_worker(view, cx);
    cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .notifications
            .iter()
            .map(|notice| notice.message.clone())
            .collect()
    })
}

/// The test backend fails every commit, so a linked commit's plan ends with
/// this notice: it shows the commit was sent to be recorded in the parent.
const NOT_RECORDED: &str = "Nothing was recorded in app because the commit in lib failed.";

#[gpui::test]
fn a_submodule_tab_commits_into_its_parent_tab_with_the_default_message(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = new_commit_view(cx);
    commit_box_window(cx, &view, linked_state(LINKED_CHILD));
    set_commit_box_text(cx, &view, "ship it\n\nbody");
    crate::view::test_support::redraw(cx);

    for drawn in [
        "record_in_parent_toggle",
        "record_in_parent_message",
        "record_in_parent_pointer",
        "record_in_parent_note",
    ] {
        assert!(cx.debug_bounds(drawn).is_some(), "{drawn} is drawn");
    }
    assert_eq!(
        parent_message_input_of(cx, &view),
        (String::new(), "Update vendor/lib: ship it".to_string()),
        "an empty parent message is the default its placeholder shows"
    );

    submit_commit_box(cx, &view);
    assert!(store_notices(cx, &view).contains(&NOT_RECORDED.to_string()));
}

#[gpui::test]
fn a_tab_that_is_no_submodule_or_amends_offers_no_parent(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    commit_box_window(cx, &view, linked_state(LINKED_PARENT));
    assert!(cx.debug_bounds("record_in_parent_toggle").is_none());

    push_state(cx, &view, linked_state(LINKED_CHILD));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, _| pane.commit_amend_enabled = true);
        });
    });
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("record_in_parent_toggle").is_none());
    assert!(cx.debug_bounds("record_in_parent_card").is_none());
}

#[gpui::test]
fn turning_recording_off_commits_the_submodule_alone(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    commit_box_window(cx, &view, linked_state(LINKED_CHILD));
    set_commit_box_text(cx, &view, "ship it");
    crate::view::test_support::redraw(cx);
    let toggle = cx
        .debug_bounds("record_in_parent_toggle")
        .expect("toggle drawn")
        .center();
    crate::view::panels::tests::simulate_counted_click(cx, toggle, 1);
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("record_in_parent_message").is_none());
    assert!(
        cx.debug_bounds("record_in_parent_toggle").is_some(),
        "to turn it on again"
    );

    let before = crate::view::test_support::repo_ops_rev(&view, cx, LINKED_CHILD);
    let commit = cx
        .debug_bounds("commit_button")
        .expect("commit button")
        .center();
    crate::view::panels::tests::simulate_counted_click(cx, commit, 1);
    let notices = store_notices(cx, &view);
    assert!(
        crate::view::test_support::repo_ops_rev(&view, cx, LINKED_CHILD) > before,
        "the submodule commits"
    );
    assert!(!notices.contains(&NOT_RECORDED.to_string()));
}

/// The parent message stays until the commit that sent it succeeds, so a
/// failed commit can be tried again with it.
#[gpui::test]
fn an_edited_parent_message_survives_a_failed_linked_commit(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (parent, child) = linked_repos();
    commit_box_window(cx, &view, linked_state(LINKED_CHILD));
    set_commit_box_text(cx, &view, "ship it");
    set_parent_message(cx, &view, "Bump lib");

    submit_commit_box(cx, &view);
    let failed = with_command_result(&child, "Commit", false);
    push_state(
        cx,
        &view,
        two_repo_state(parent.clone(), failed, LINKED_CHILD),
    );
    assert_eq!(parent_message_input_of(cx, &view).0, "Bump lib");

    push_state(cx, &view, linked_state(LINKED_CHILD));
    submit_commit_box(cx, &view);
    let done = with_command_result(&child, "Commit", true);
    push_state(cx, &view, two_repo_state(parent, done, LINKED_CHILD));
    assert_eq!(parent_message_input_of(cx, &view).0, "");
}

#[gpui::test]
fn a_parent_message_stays_with_its_submodule_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    commit_box_window(cx, &view, linked_state(LINKED_CHILD));
    set_parent_message(cx, &view, "Bump lib");

    push_state(cx, &view, linked_state(LINKED_PARENT));
    assert_eq!(parent_message_input_of(cx, &view).0, "");
    push_state(cx, &view, linked_state(LINKED_CHILD));
    assert_eq!(parent_message_input_of(cx, &view).0, "Bump lib");
}

/// While another linked commit runs the store commits the submodule alone,
/// so the form sends a plain commit and says why.
#[gpui::test]
fn a_running_linked_commit_keeps_the_next_commit_out_of_the_parent(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (parent, child) = linked_repos();
    let mut other = staged_repo(83);
    other.spec.workdir = "/tmp/linked/app/vendor/other".into();
    let running = gitcomet_state::model::LinkedCommit {
        child: other.id,
        parent: LINKED_PARENT,
        path: "vendor/other".into(),
        parent_message: "Update vendor/other".into(),
        push: true,
        hooks: gitcomet_core::services::GitHooks::Run,
        stage: gitcomet_state::model::LinkedCommitStage::PushChild,
        child_commit: None,
        parent_commit: None,
    };
    let state = Arc::new(AppState {
        repos: vec![parent, child, other],
        active_repo: Some(LINKED_CHILD),
        linked_commit: Some(running),
        ..AppState::test_default()
    });
    commit_box_window(cx, &view, state);
    set_commit_box_text(cx, &view, "ship it");
    crate::view::test_support::redraw(cx);
    assert!(cx.debug_bounds("record_in_parent_waiting").is_some());
    assert!(cx.debug_bounds("record_in_parent_message").is_none());

    let before = crate::view::test_support::repo_ops_rev(&view, cx, LINKED_CHILD);
    submit_commit_box(cx, &view);
    let notices = store_notices(cx, &view);
    assert!(crate::view::test_support::repo_ops_rev(&view, cx, LINKED_CHILD) > before);
    assert!(
        notices
            .iter()
            .all(|notice| !notice.contains("without recording")),
        "a plain commit, which the store does not explain: {notices:?}"
    );
}

/// A submodule tab whose own submodule has changes asks first, then records
/// the commit in its parent with the shelve in its own step.
#[gpui::test]
fn the_leave_behind_prompt_in_a_submodule_tab_still_records_in_the_parent(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = new_commit_view(cx);
    let (parent, _) = linked_repos();
    let mut child = staged_repo_with_dirty_submodule(LINKED_CHILD.0);
    child.spec.workdir = "/tmp/linked/app/vendor/lib".into();
    child.superprojects = vec![std::path::PathBuf::from("/tmp/linked/app")].into();
    commit_box_window(cx, &view, two_repo_state(parent, child, LINKED_CHILD));
    set_commit_box_text(cx, &view, "ship it");
    submit_commit_box(cx, &view);
    assert!(leave_behind_prompt(cx, &view).is_some());

    click_leave_behind_answer(cx, "submodule_leave_behind_shelve");
    assert!(store_notices(cx, &view).contains(&NOT_RECORDED.to_string()));
}

#[gpui::test]
fn closing_the_push_stopped_prompt_keeps_both_commits_local(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (parent, child) = linked_repos();
    let plan = gitcomet_state::model::LinkedCommit {
        child: LINKED_CHILD,
        parent: LINKED_PARENT,
        path: "vendor/lib".into(),
        parent_message: "Update vendor/lib".into(),
        push: true,
        hooks: gitcomet_core::services::GitHooks::Run,
        stage: gitcomet_state::model::LinkedCommitStage::PushStopped,
        child_commit: None,
        parent_commit: None,
    };
    let prompt = gitcomet_state::model::LinkedPushPrompt {
        generation: 1,
        child: LINKED_CHILD,
        parent: LINKED_PARENT,
        error: "! [rejected] main -> main (fetch first)".into(),
    };
    let state = Arc::new(AppState {
        repos: vec![parent, child],
        active_repo: Some(LINKED_CHILD),
        linked_commit: Some(plan),
        ..AppState::test_default()
    });
    commit_box_window(cx, &view, Arc::clone(&state));
    push_state(
        cx,
        &view,
        Arc::new(AppState {
            linked_push_prompt: Some(prompt),
            linked_push_prompt_generation: 1,
            ..(*state).clone()
        }),
    );
    let open =
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
    assert!(
        matches!(open, Some(PopoverKind::LinkedPushConfirm(_))),
        "{open:?}"
    );
    for answer in [
        "linked_push_keep_local",
        "linked_push_merge",
        "linked_push_rebase",
    ] {
        assert!(cx.debug_bounds(answer).is_some(), "{answer} is drawn");
    }

    click_leave_behind_answer(cx, "linked_push_keep_local");
    let notices = store_notices(cx, &view);
    assert!(
        notices.contains(&"lib and app keep their commits local. Push lib before app.".to_string()),
        "{notices:?}"
    );
    assert!(cx.update(|_window, app| view.read(app).store.snapshot().linked_commit.is_none()));
}

/// [`amendable_repo`] once Git has said who a commit would be from.
fn repo_with_authors(
    id: u64,
    you: gitcomet_core::commit_identity::CommitIdentityState,
) -> gitcomet_state::model::RepoState {
    let mut repo = amendable_repo(id);
    repo.commit_authors = Some(Arc::new(gitcomet_core::commit_identity::CommitAuthors {
        author: you.clone(),
        committer: you,
        picked: None,
        amended: Some(commit_identity("other")),
    }));
    repo.commit_authors_rev = 1;
    repo
}

fn commit_identity(name: &str) -> gitcomet_core::commit_identity::CommitIdentity {
    gitcomet_core::commit_identity::CommitIdentity {
        name: name.into(),
        email: format!("{name}@example.invalid"),
    }
}

#[gpui::test]
fn the_author_line_explains_what_it_leaves_out(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::{hover_tooltip, redraw};
    use gitcomet_core::commit_identity::CommitIdentityState;

    let (view, cx) = new_commit_view(cx);
    let hover = |cx: &mut gpui::VisualTestContext| hover_tooltip(cx, "commit_author_line");
    // What the tooltip says now, without moving the pointer.
    let resting = |cx: &mut gpui::VisualTestContext| {
        crate::kit::tooltip::clear_visible_tooltip_text_for_test();
        redraw(cx);
        crate::kit::tooltip::tooltip_text_for_test()
    };
    let repo = repo_with_authors(73, CommitIdentityState::Known(commit_identity("me")));
    let repo_id = repo.id;
    commit_box_window(cx, &view, app_state_with_repo(repo, repo_id));
    assert_eq!(hover(cx), None, "the line says it all");

    toggle_amend(cx, &view);
    cx.run_until_parked();
    let amending = resting(cx).expect("why another author is kept");
    assert!(
        amending.starts_with("Amending keeps the previous commit's author.\nAuthor: other "),
        "{amending}"
    );
    toggle_amend(cx, &view);
    cx.run_until_parked();
    assert_eq!(resting(cx), None, "the pointer still rests on the line");

    let nobody = CommitIdentityState::Missing {
        reason: "no email was given".into(),
    };
    let repo = repo_with_authors(74, nobody);
    let repo_id = repo.id;
    commit_box_window(cx, &view, app_state_with_repo(repo, repo_id));
    let missing = hover(cx).expect("how to set an identity");
    assert!(
        missing.ends_with("\nGit says: no email was given"),
        "{missing}"
    );
}

#[gpui::test]
fn the_author_line_holds_its_place_until_git_answers(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::commit_identity::CommitIdentityState;

    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (view, cx) = new_commit_view(cx);
    let you = CommitIdentityState::Known(commit_identity("me"));
    let (before, after) = (amendable_repo(76), repo_with_authors(76, you));
    let repo_id = before.id;
    let push = |cx: &mut gpui::VisualTestContext, state: Arc<AppState>| {
        cx.update(|_window, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
        cx.run_until_parked();
    };
    commit_box_window(cx, &view, app_state_with_repo(before.clone(), repo_id));
    let empty = cx
        .debug_bounds("commit_author_line_empty")
        .expect("space for the answer");
    assert!(empty.size.height > px(0.0));

    push(cx, app_state_with_repo(after, repo_id));
    assert_eq!(cx.debug_bounds("commit_author_line"), Some(empty));

    // A product's resolver takes over before an answer: the space goes too.
    push(cx, app_state_with_repo(before.clone(), repo_id));
    let mut state = (*app_state_with_repo(before, repo_id)).clone();
    state.commit_identity_resolver_installed = true;
    push(cx, Arc::new(state));
    assert!(cx.debug_bounds("commit_button").is_some());
    for selector in ["commit_author_line", "commit_author_line_empty"] {
        assert!(cx.debug_bounds(selector).is_none(), "{selector}");
    }
}
