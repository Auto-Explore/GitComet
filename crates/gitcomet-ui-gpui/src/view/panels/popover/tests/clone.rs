use super::branch::wait_until;
use super::*;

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

fn press_space(cx: &mut gpui::VisualTestContext) {
    cx.simulate_keystrokes("space");
    cx.update(|window, app| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").unwrap(),
            }),
            app,
        );
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

fn unique_parent_dir(label: &str) -> std::path::PathBuf {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "gitcomet-ui-clone-popover-{label}-{}-{suffix}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).expect("test parent directory to be created");
    path
}

#[gpui::test]
fn clone_repo_popover_renders_shortcut_hints_and_separators(cx: &mut gpui::TestAppContext) {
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
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    for selector in ["clone_repo_cancel_hint", "clone_repo_go_hint"] {
        let keys = cx.debug_bounds(selector).expect("clone shortcut hint");
        assert_eq!(keys.size.height, gpui::px(16.), "{selector}");
    }
    cx.debug_bounds("clone_repo_cancel_end_slot_separator")
        .expect("expected clone Cancel shortcut separator");
    cx.debug_bounds("clone_repo_go_end_slot_separator")
        .expect("expected clone shortcut separator");
}

#[gpui::test]
fn clone_repo_popover_escape_closes_from_parent_input(cx: &mut gpui::TestAppContext) {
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
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                let focus = host
                    .clone_repo_parent_dir_input
                    .read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to close clone popover");
    assert!(
        store.snapshot().clone.is_none(),
        "expected Escape to avoid starting a clone"
    );
}

#[gpui::test]
fn clone_repo_popover_escape_closes_from_browse_button(cx: &mut gpui::TestAppContext) {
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
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                window.focus(&host.clone_repo_browse_focus_handle, cx);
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
        "expected Escape to close clone popover from Browse"
    );
    assert!(
        store.snapshot().clone.is_none(),
        "expected Escape from Browse to avoid starting a clone"
    );
}

#[gpui::test]
fn clone_repo_popover_tabs_between_inputs_buttons_and_wraps(cx: &mut gpui::TestAppContext) {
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
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.clone_repo_url_input.update(cx, |input, cx| {
                    input.set_text("http://example.com/org/repo.git", cx)
                });
                host.clone_repo_parent_dir_input
                    .update(cx, |input, cx| input.set_text("/tmp", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_url_input.read(app).focus_handle(),
            "expected clone popover to focus the URL input first",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_parent_dir_input.read(app).focus_handle(),
            "expected Tab to move from clone URL to parent dir",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_browse_focus_handle.clone(),
            "expected Tab to move from clone parent dir to Browse",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let options_toggle = cx
        .debug_bounds("clone_repo_options_toggle")
        .expect("the Clone options row");
    cx.update(|window, app| {
        let focused = window.focused(app).expect("a focused control");
        let host = view.read(app).popover_host.read(app);
        assert_ne!(focused, host.clone_repo_browse_focus_handle);
        assert_ne!(focused, host.clone_repo_focus.cancel);
    });
    press_space(cx);
    assert!(
        cx.debug_bounds("clone_repo_single_branch").is_some(),
        "Space on the row Tab reached after Browse opens the options"
    );
    press_space(cx);
    assert!(
        cx.debug_bounds("clone_repo_single_branch").is_none(),
        "and Space again folds them away"
    );
    assert_eq!(
        cx.debug_bounds("clone_repo_options_toggle"),
        Some(options_toggle)
    );

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_focus.cancel.clone(),
            "expected Tab to move from Clone options to Cancel",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_focus.submit.clone(),
            "expected Tab to move from Cancel to Clone",
        );
    });

    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_url_input.read(app).focus_handle(),
            "expected Tab to wrap from Clone back to URL",
        );
    });

    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert_window_focus(
            window,
            app,
            host.clone_repo_focus.submit.clone(),
            "expected Shift-Tab to wrap from URL back to Clone",
        );
    });
}

#[gpui::test]
fn clone_repo_popover_enter_from_parent_input_submits_and_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let url = "http://example.com/org/repo.git";
    let parent = unique_parent_dir("enter");
    let expected_dest = parent.join("repo");

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.clone_repo_url_input
                    .update(cx, |input, cx| input.set_text(url, cx));
                host.clone_repo_parent_dir_input.update(cx, |input, cx| {
                    input.set_text(parent.display().to_string(), cx);
                });
                let focus = host
                    .clone_repo_parent_dir_input
                    .read_with(cx, |input, _| input.focus_handle());
                window.focus(&focus, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Enter to close clone popover");

    // AppStore dispatch is asynchronous, so wait until the reducer records the clone request.
    wait_until("clone op to be recorded", || {
        let snapshot = store.snapshot();
        snapshot
            .clone
            .as_ref()
            .is_some_and(|op| &*op.url == url && op.dest.as_ref() == &expected_dest)
    });

    let snapshot = store.snapshot();
    let op = snapshot
        .clone
        .as_ref()
        .expect("expected clone op to be recorded");
    assert_eq!(&*op.url, url);
    assert_eq!(op.dest.as_ref(), &expected_dest);
}

#[gpui::test]
fn clone_repo_popover_clone_button_requires_parent_path(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let url = "http://example.com/org/repo.git";

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.clone_repo_url_input
                    .update(cx, |input, cx| input.set_text(url, cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "clone_repo_go_hint");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected incomplete clone form to keep the popover open"
    );
    assert!(
        store.snapshot().clone.is_none(),
        "expected missing parent path to keep Clone disabled"
    );
}

#[gpui::test]
fn clone_repo_browse_opens_at_the_typed_parent_folder(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let parent = unique_parent_dir("browse");
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.clone_repo_parent_dir_input.update(cx, |input, cx| {
                    input.set_text(parent.display().to_string(), cx);
                });
            });
        });
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "clone_repo_browse");
    assert!(cx.did_prompt_for_paths(), "Browse opens a folder dialog");
    let mut directory = None;
    cx.simulate_path_prompt_response(|options| {
        directory = options.directory.clone();
        None
    });
    let _ = std::fs::remove_dir_all(&parent);
    assert_eq!(directory, Some(parent));
}

/// Deactivating the window clears focus and leaves the popover open. Tab then
/// enters the popover, never a control of the window behind it.
#[gpui::test]
fn clone_repo_popover_takes_tab_after_the_window_is_reactivated(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    for (key, expect_first) in [("tab", true), ("shift-tab", false)] {
        cx.deactivate_window();
        cx.update(|window, _| window.activate());
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
            assert!(window.focused(app).is_none(), "deactivation clears focus");
            assert!(view.read(app).popover_host.read(app).is_open());
        });
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        cx.update(|window, app| {
            let host = view.read(app).popover_host.read(app);
            let expected = if expect_first {
                host.clone_repo_url_input.read(app).focus_handle()
            } else {
                host.clone_repo_focus.submit.clone()
            };
            // Clone is disabled without a URL, so backwards lands on Cancel.
            let landed = window.focused(app) == Some(expected)
                || (!expect_first
                    && window.focused(app) == Some(host.clone_repo_focus.cancel.clone()));
            assert!(
                landed,
                "{key} enters the popover, got {:?}",
                window.focused(app)
            );
            assert!(host.tab_scope.contains_focused(window, app));
        });
    }
}

fn open_clone_popover(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    url: &str,
    parent: &std::path::Path,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CloneRepo,
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.clone_repo_url_input
                    .update(cx, |input, cx| input.set_text(url, cx));
                host.clone_repo_parent_dir_input.update(cx, |input, cx| {
                    input.set_text(parent.display().to_string(), cx);
                });
            });
        });
    });
    draw(cx);
}

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

fn type_clone_options(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    typed: [&str; 3],
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                for (input, text) in host.clone_repo_options.inputs().into_iter().zip(typed) {
                    input.update(cx, |input, cx| input.set_text(text, cx));
                }
            });
        });
    });
    draw(cx);
}

fn typed_clone_options(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> std::result::Result<gitcomet_state::model::CloneOptions, clone_repo::UnusableOption> {
    cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .clone_repo_options
            .read(app)
    })
}

fn clone_dialog_is_open(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> bool {
    cx.update(|_window, app| view.read(app).popover_host.read(app).is_open())
}

fn git(directory: &std::path::Path, args: &[&str]) -> String {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[gpui::test]
fn clone_options_are_closed_until_asked_for_and_reach_the_clone(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let source = unique_parent_dir("options-source").join("project");
    std::fs::create_dir(&source).expect("a directory for the repository to clone");
    git(&source, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.email", "you@example.com"),
        ("user.name", "You"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
    ] {
        git(&source, &["config", key, value]);
    }
    std::fs::write(source.join("a.txt"), "one\n").expect("a file to commit");
    git(&source, &["add", "a.txt"]);
    git(&source, &["commit", "-q", "-m", "init"]);
    git(&source, &["tag", "v1"]);
    git(&source, &["branch", "release"]);
    let parent = unique_parent_dir("options");
    open_clone_popover(&view, cx, &source.display().to_string(), &parent);

    assert!(cx.debug_bounds("clone_repo_options_toggle").is_some());
    for hidden in [
        "clone_repo_single_branch",
        "clone_repo_no_tags",
        "clone_repo_update_submodules",
        "clone_repo_options_summary",
    ] {
        assert!(cx.debug_bounds(hidden).is_none(), "{hidden}");
    }
    assert_eq!(
        typed_clone_options(&view, cx),
        Ok(gitcomet_state::model::CloneOptions::default()),
        "left alone, the options make a plain clone"
    );

    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    type_clone_options(&view, cx, ["release", "3", "upstream"]);
    for checkbox in [
        "clone_repo_single_branch",
        "clone_repo_no_tags",
        "clone_repo_update_submodules",
    ] {
        click_debug_selector(cx, checkbox);
        draw(cx);
    }
    assert_eq!(
        typed_clone_options(&view, cx),
        Ok(gitcomet_state::model::CloneOptions {
            branch: Some("release".to_owned()),
            single_branch: true,
            depth: std::num::NonZeroU32::new(3),
            no_tags: true,
            remote_name: Some("upstream".to_owned()),
            update_submodules: true,
        })
    );

    click_debug_selector(cx, "clone_repo_go");
    let cloned = parent.join("project");
    wait_until("the clone to finish", || {
        store.snapshot().clone.as_ref().is_some_and(|op| {
            op.dest.as_ref() == &cloned
                && matches!(
                    op.status,
                    gitcomet_state::model::CloneOpStatus::FinishedOk
                        | gitcomet_state::model::CloneOpStatus::FinishedErr(_)
                )
        })
    });
    assert_eq!(
        store.snapshot().clone.as_ref().expect("the clone").status,
        gitcomet_state::model::CloneOpStatus::FinishedOk
    );
    assert_eq!(git(&cloned, &["branch", "--show-current"]), "release");
    assert_eq!(git(&cloned, &["remote"]), "upstream");
    assert_eq!(
        git(
            &cloned,
            &["for-each-ref", "--format=%(refname)", "refs/remotes"]
        ),
        "refs/remotes/upstream/release",
        "only the one branch is fetched"
    );
    assert_eq!(git(&cloned, &["tag"]), "");
}

#[gpui::test]
fn a_depth_that_is_no_count_blocks_the_clone_and_keeps_its_field_open(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let parent = unique_parent_dir("depth");
    open_clone_popover(&view, cx, "http://example.com/org/repo.git", &parent);
    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    let below_the_depth = cx
        .debug_bounds("clone_repo_no_tags")
        .expect("the checkbox under the depth");

    for not_a_count in ["many", "0", "-1", "1.5"] {
        type_clone_options(&view, cx, ["", not_a_count, ""]);
        let reason = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .clone_repo_disabled_reason(app)
        });
        assert_eq!(
            reason,
            Some("Enter the depth as a whole number above zero."),
            "{not_a_count}"
        );
        assert!(
            cx.debug_bounds("clone_repo_depth_error").is_some(),
            "{not_a_count}: the field says what is wrong with it"
        );
        assert_eq!(
            cx.debug_bounds("clone_repo_no_tags"),
            Some(below_the_depth),
            "{not_a_count}: saying so moves nothing under the field"
        );
        click_debug_selector(cx, "clone_repo_go");
        draw(cx);
        assert!(
            clone_dialog_is_open(&view, cx),
            "{not_a_count}: the dialog stays for the depth to be corrected"
        );
    }
    assert!(store.snapshot().clone.is_none());

    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    assert!(
        cx.debug_bounds("clone_repo_depth_field").is_some(),
        "the row does not fold a field that is wrong out of sight"
    );
    type_clone_options(&view, cx, ["", "2", ""]);
    assert!(cx.debug_bounds("clone_repo_depth_error").is_none());
    assert!(
        cx.debug_bounds("clone_repo_depth_field").is_some(),
        "and the section is still open once the depth is right"
    );
    assert_eq!(
        typed_clone_options(&view, cx).map(|options| options.depth),
        Ok(std::num::NonZeroU32::new(2))
    );

    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    assert!(cx.debug_bounds("clone_repo_depth_field").is_none());
    click_debug_selector(cx, "clone_repo_go");
    draw(cx);
    assert!(!clone_dialog_is_open(&view, cx));
}

#[gpui::test]
fn a_remote_name_that_starts_with_a_dash_blocks_the_clone_and_says_so_at_its_field(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let parent = unique_parent_dir("remote-name");
    open_clone_popover(&view, cx, "http://example.com/org/repo.git", &parent);
    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    let below_the_name = cx
        .debug_bounds("clone_repo_update_submodules")
        .expect("the checkbox under the remote name");

    type_clone_options(&view, cx, ["", "", "-example"]);

    let reason = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .clone_repo_disabled_reason(app)
    });
    assert_eq!(
        reason,
        Some("Enter a remote name that does not start with a dash.")
    );
    assert!(cx.debug_bounds("clone_repo_remote_name_error").is_some());
    assert!(
        cx.debug_bounds("clone_repo_depth_error").is_none(),
        "the depth is not what is wrong"
    );
    assert_eq!(
        cx.debug_bounds("clone_repo_update_submodules"),
        Some(below_the_name),
        "saying so moves nothing under the field"
    );
    click_debug_selector(cx, "clone_repo_go");
    draw(cx);
    assert!(clone_dialog_is_open(&view, cx));
    assert!(store.snapshot().clone.is_none());

    type_clone_options(&view, cx, ["", "many", "-example"]);
    for field in ["clone_repo_depth_error", "clone_repo_remote_name_error"] {
        assert!(
            cx.debug_bounds(field).is_some(),
            "{field}: each field that is wrong says so"
        );
    }

    type_clone_options(&view, cx, ["", "", "up-stream"]);
    assert!(cx.debug_bounds("clone_repo_remote_name_error").is_none());
    assert_eq!(
        typed_clone_options(&view, cx).map(|options| options.remote_name),
        Ok(Some("up-stream".to_owned()))
    );
}

#[gpui::test]
fn the_open_options_scroll_inside_a_window_of_the_minimum_size(cx: &mut gpui::TestAppContext) {
    the_open_options_scroll_inside_the_smallest_window_at(100, cx);
}

#[gpui::test]
fn the_open_options_scroll_inside_a_window_of_the_minimum_size_at_twice_the_scale(
    cx: &mut gpui::TestAppContext,
) {
    the_open_options_scroll_inside_the_smallest_window_at(200, cx);
}

fn the_open_options_scroll_inside_the_smallest_window_at(
    percent: u32,
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let window_size = crate::app::main_window_min_size_for_percent(percent);
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        crate::ui_scale::set_default(app, percent);
        view.update(app, |view, cx| {
            view.apply_ui_scale_percent(percent, window, cx)
        });
    });
    cx.simulate_resize(window_size);
    cx.update(|window, app| {
        assert_eq!(
            crate::ui_scale::design_scale_factor_from_window(window),
            percent as f32 / 100.0,
            "the window draws at the scale under test"
        );
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::CloneRepo, window, cx);
            });
        });
    });
    draw(cx);
    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);

    let viewport = cx.debug_bounds("clone_repo_scroll").expect("the body");
    for button in ["clone_repo_cancel", "clone_repo_go"] {
        let bounds = cx.debug_bounds(button).expect(button);
        assert!(
            bounds.bottom() <= window_size.height,
            "{button} ends at {:?} in a window {:?} tall",
            bounds.bottom(),
            window_size.height
        );
        assert!(
            bounds.top() >= viewport.bottom(),
            "{button} is under the body"
        );
    }
    let last_field = cx
        .debug_bounds("clone_repo_remote_name_field")
        .expect("the last field");
    assert!(
        last_field.bottom() > viewport.bottom(),
        "the open section is taller than the body can show: {last_field:?} in {viewport:?}"
    );

    cx.update(|window, app| {
        let url = view
            .read(app)
            .popover_host
            .read(app)
            .clone_repo_url_input
            .read(app)
            .focus_handle();
        window.focus(&url, app);
    });
    draw(cx);
    let first_field = cx
        .debug_bounds("clone_repo_url_field")
        .expect("the first field");
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-20.0))),
        ..Default::default()
    });
    draw(cx);
    draw(cx);
    let scrolled = cx
        .debug_bounds("clone_repo_url_field")
        .expect("the first field");
    assert!(
        scrolled.top() < first_field.top(),
        "the wheel scrolls the body, and the focused field does not pull it back: \
         {scrolled:?} from {first_field:?}"
    );

    let remote_name = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.clone_repo_options.inputs()[2].read(app).focus_handle()
    });
    for _ in 0..12 {
        if cx.update(|window, _app| remote_name.is_focused(window)) {
            break;
        }
        cx.simulate_keystrokes("tab");
        draw(cx);
    }
    assert!(cx.update(|window, _app| remote_name.is_focused(window)));
    draw(cx);
    let last_field = cx
        .debug_bounds("clone_repo_remote_name_field")
        .expect("the last field");
    assert!(
        last_field.top() >= viewport.top() && last_field.bottom() <= viewport.bottom(),
        "Tab brought the field it reached into view: {last_field:?} in {viewport:?}"
    );
}

#[gpui::test]
fn options_folded_away_stay_in_sight_and_in_force(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let parent = unique_parent_dir("folded");
    open_clone_popover(&view, cx, "http://example.com/org/repo.git", &parent);
    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    type_clone_options(&view, cx, ["release", "", ""]);
    click_debug_selector(cx, "clone_repo_no_tags");
    draw(cx);

    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);

    assert!(cx.debug_bounds("clone_repo_no_tags").is_none());
    assert!(cx.debug_bounds("clone_repo_options_summary").is_some());
    assert_eq!(
        typed_clone_options(&view, cx),
        Ok(gitcomet_state::model::CloneOptions {
            branch: Some("release".to_owned()),
            no_tags: true,
            ..Default::default()
        })
    );
}

#[gpui::test]
fn opening_the_clone_dialog_again_starts_with_no_options(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let parent = unique_parent_dir("again");
    open_clone_popover(&view, cx, "http://example.com/org/repo.git", &parent);
    click_debug_selector(cx, "clone_repo_options_toggle");
    draw(cx);
    type_clone_options(&view, cx, ["release", "3", "upstream"]);
    for checkbox in [
        "clone_repo_single_branch",
        "clone_repo_no_tags",
        "clone_repo_update_submodules",
    ] {
        click_debug_selector(cx, checkbox);
        draw(cx);
    }
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
        });
    });
    draw(cx);

    open_clone_popover(&view, cx, "http://example.com/org/repo.git", &parent);

    assert!(cx.debug_bounds("clone_repo_no_tags").is_none());
    assert!(cx.debug_bounds("clone_repo_options_summary").is_none());
    assert_eq!(
        typed_clone_options(&view, cx),
        Ok(gitcomet_state::model::CloneOptions::default())
    );
}

#[cfg(target_os = "linux")]
enum CaptureAnchor {
    Corner,
    Centred,
}

#[cfg(target_os = "linux")]
fn capture_clone_dialog(
    cx: &mut gpui::HeadlessAppContext,
    handle: gpui::WindowHandle<GitCometView>,
    anchor: CaptureAnchor,
    percent: u32,
    path: &std::path::Path,
    states: &[(&str, bool, [&str; 3], bool)],
) {
    for (theme_name, theme) in [
        ("dark", AppTheme::gitcomet_dark()),
        ("light", AppTheme::gitcomet_light()),
    ] {
        for (state, expanded, typed, checked) in states {
            handle
                .update(cx, |view, window, cx| {
                    view.set_theme(theme, cx);
                    crate::ui_scale::set_default(cx, percent);
                    view.apply_ui_scale_percent(percent, window, cx);
                    crate::ui_scale::apply_to_window(window, percent);
                    view.popover_host.update(cx, |host, cx| {
                        match anchor {
                            CaptureAnchor::Corner => host.open_popover_at(
                                PopoverKind::CloneRepo,
                                gpui::point(px(40.0), px(40.0)),
                                window,
                                cx,
                            ),
                            CaptureAnchor::Centred => {
                                host.open_popover_centered(PopoverKind::CloneRepo, window, cx);
                            }
                        }
                        host.clone_repo_url_input.update(cx, |input, cx| {
                            input.set_text("https://example.com/org/repo.git", cx);
                        });
                        host.clone_repo_parent_dir_input.update(cx, |input, cx| {
                            input.set_text("/home/someone/src", cx);
                        });
                        for (input, text) in
                            host.clone_repo_options.inputs().into_iter().zip(*typed)
                        {
                            input.update(cx, |input, cx| input.set_text(text, cx));
                        }
                        host.clone_repo_options.show_for_test(*expanded, *checked);
                        cx.notify();
                    });
                })
                .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(path.join(format!("{theme_name}-{percent}-{state}.png")))
                .unwrap();
        }
    }
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders Clone dialog previews using the native text backend and a GPU"]
fn clone_dialog_visual_capture() {
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let directory = std::env::var_os("GITCOMET_CLONE_DIALOG_PREVIEWS").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/clone-dialog-preview")
        },
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&directory).unwrap();
    let filled = ["release", "3", "upstream"];
    let empty = ["", "", ""];
    let wrong_depth = ["", "many", ""];
    let wrong_remote_name = ["", "", "-example"];
    let both_wrong = ["", "many", "-example"];
    let open = |cx: &mut gpui::HeadlessAppContext, size: gpui::Size<gpui::Pixels>| {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        cx.open_window(size, |window, app| {
            app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
        })
        .unwrap()
    };

    let roomy = open(&mut cx, gpui::size(px(1700.0), px(1300.0)));
    for percent in [100, 200] {
        capture_clone_dialog(
            &mut cx,
            roomy,
            CaptureAnchor::Corner,
            percent,
            &directory,
            &[
                ("closed", false, empty, false),
                ("open-empty", true, empty, false),
                ("open-filled", true, filled, true),
                ("folded", false, filled, true),
                ("depth-wrong", true, wrong_depth, false),
                ("remote-name-wrong", true, wrong_remote_name, false),
                ("both-wrong", true, both_wrong, false),
            ],
        );
    }
    for percent in [100, 200] {
        cx.update(|app| {
            crate::ui_scale::set_default(app, percent);
        });
        let smallest = open(
            &mut cx,
            crate::app::main_window_min_size_for_percent(percent),
        );
        capture_clone_dialog(
            &mut cx,
            smallest,
            CaptureAnchor::Centred,
            percent,
            &directory,
            &[
                ("smallest-open-filled", true, filled, true),
                ("smallest-depth-wrong", true, wrong_depth, false),
                ("smallest-remote-name-wrong", true, wrong_remote_name, false),
            ],
        );
    }
}
