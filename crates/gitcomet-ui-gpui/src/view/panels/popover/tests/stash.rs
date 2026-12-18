mod external;
mod images;
mod layout;
mod scrolling;
mod toolbar;

use super::branch::{click_debug_selector, create_tracking_store, wait_until};
use super::*;
use crate::test_support::{git, refresh_and_draw};
use gitcomet_state::msg::StoreEvent;
use std::fs;

fn stash_store() -> (
    tempfile::TempDir,
    AppStore,
    smol::channel::Receiver<StoreEvent>,
    RepoId,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join("a.txt"), "base\n").unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-qm", "base"]);
    fs::write(root.join("a.txt"), "base\nstaged\n").unwrap();
    git(root, &["add", "a.txt"]);
    fs::write(root.join("a.txt"), "base\nstaged\none\ntwo\n").unwrap();
    fs::write(root.join("new.txt"), "untracked\n").unwrap();
    let (store, events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    store.disable_repo_monitors_for_test();
    store.dispatch(Msg::OpenRepo(root.to_owned()));
    wait_until("repository status", || {
        store
            .snapshot()
            .repos
            .iter()
            .any(|repo| repo.status.ready().is_some())
    });
    let repo_id = store.snapshot().active_repo.unwrap();
    (dir, store, events, repo_id)
}

fn wait_for_stash_control(cx: &mut gpui::VisualTestContext, name: &'static str) {
    wait_until(name, || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.debug_bounds(name).is_some()
    });
}

fn wait_for_stash_close(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    wait_until("stash dialog to close", || {
        cx.run_until_parked();
        !cx.update(|_, app| view.read(app).popover_host.read(app).is_open())
    });
}

fn open_named_stash(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    seed: StashSeed,
) {
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.open_popover_centered(PopoverKind::StashPrompt(seed), window, cx);
            host.stash_message_input
                .update(cx, |input, cx| input.set_text("part", cx));
        });
    });
    wait_for_stash_control(cx, "stash_check_1");
}

// Release the worker even if a future regression waits for it on the UI
// thread. The channel handshake, not a duration, is the success condition.
fn while_worker_is_paused(store: &AppStore, input: impl FnOnce()) {
    let paused = store.pause_worker_for_test();
    let (release, returned) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = returned.recv_timeout(std::time::Duration::from_secs(5));
        drop(paused);
        result
    });
    input();
    let _ = release.send(());
    worker
        .join()
        .unwrap()
        .expect("stash input blocked on the store worker");
}

#[gpui::test]
fn stash_reads_return_before_worker_release_and_only_show_the_latest_file(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            while_worker_is_paused(&store, || {
                host.open_popover_centered(PopoverKind::StashPrompt(StashSeed::All), window, cx);
                host.stash_message_input
                    .update(cx, |input, cx| input.set_text("draft", cx));
            });
        });
    });
    wait_for_stash_control(cx, "stash_check_1");
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            while_worker_is_paused(&store, || {
                for (file, area) in [
                    ("a.txt", DiffArea::Staged),
                    ("new.txt", DiffArea::Unstaged),
                    ("a.txt", DiffArea::Unstaged),
                ] {
                    host.open_stash_file(file.into(), area, window, cx);
                }
                host.stash_message_input.update(cx, |input, cx| {
                    input.replace_utf8_range(5..5, " changed", cx)
                });
                assert_eq!(host.stash_message_input.read(cx).text(), "draft changed");
            });
        });
    });
    wait_until("latest stash preview", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.stash_preview_renderer().is_some_and(|renderer| {
                renderer.read(app).rendered_diff_target()
                    == Some(&gitcomet_core::domain::DiffTarget::working_tree(
                        "a.txt".into(),
                        DiffArea::Unstaged,
                    ))
            })
        })
    });
}

#[gpui::test]
fn stash_menu_has_apply_pop_and_drop_entries(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(8);
    let index = 3usize;
    let target = crate::view::test_support::stash_target(index, "a", "WIP", None);

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StashMenu {
                            repo_id,
                            stash: target.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected stash context menu model");

        let apply_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Apply stash" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            apply_action,
            Some(ContextMenuAction::Stash { purpose: StashPickerPurpose::Apply,
                repo_id: rid,
                stash
            }) if rid == repo_id && stash == target
        ));

        let pop_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Pop stash" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            pop_action,
            Some(ContextMenuAction::Stash { purpose: StashPickerPurpose::Pop,
                repo_id: rid,
                stash
            }) if rid == repo_id && stash == target
        ));

        let drop_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Drop stash" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            drop_action,
            Some(ContextMenuAction::Stash { purpose: StashPickerPurpose::Drop,
                repo_id: rid,
                stash
            }) if rid == repo_id && stash == target
        ));

        let labels = model.entry_labels_with_extension_entry("Extension entry");
        assert_eq!(
            labels[labels.len() - 2..],
            ["Extension entry", "Drop stash"],
            "an extension's entries sit above Drop"
        );
    });
}

#[gpui::test]
fn stash_menu_drop_action_opens_drop_confirm_popover(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("stash-drop-prompt");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    super::section_menus::replace_stashes(
        &view,
        cx,
        vec![super::section_menus::stash(0, "a", "Drop me")],
    );
    let target = store.snapshot().repos[0].stash_targets().next().unwrap();

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.popover_anchor = Some(PopoverAnchor::Point(point(px(32.0), px(48.0))));
                host.context_menu_activate_action(
                    ContextMenuAction::Stash {
                        purpose: StashPickerPurpose::Drop,
                        repo_id,
                        stash: target.clone(),
                    },
                    window,
                    cx,
                );

                match host.popover.as_ref() {
                    Some(PopoverKind::StashDropConfirm {
                        repo_id: rid,
                        stash,
                    }) => {
                        assert_eq!(*rid, repo_id);
                        assert_eq!(stash, &target);
                    }
                    _ => panic!("expected stash drop confirm popover to open"),
                }
            });
        });
    });
}

#[gpui::test]
fn stash_prompt_escape_cancels(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("stash-escape");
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
                    PopoverKind::StashPrompt(StashSeed::All).invoked_by("stash_btn".into()),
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
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("stash_btn"));
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to close stash popover");
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, None);
    });
    cx.update(|window, app| {
        let root = view.read(app);
        let main_focus = root
            .popover_host
            .read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .clone();
        assert!(
            main_focus.is_focused(window),
            "expected Escape to move focus away from the Stash button"
        );
    });
    assert!(
        repo.actions().is_empty(),
        "expected Escape to cancel without creating a stash"
    );
}

#[gpui::test]
fn stash_prompt_keeps_the_draft_on_outside_click_and_closes_with_x(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_check_1");
    cx.simulate_click(point(px(2.0), px(2.0)), gpui::Modifiers::default());
    refresh_and_draw(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(host.is_open());
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
    });
    click_debug_selector(cx, "stash_close");
    wait_for_stash_close(&view, cx);
    assert!(git(dir.path(), &["stash", "list"]).is_empty());
    assert!(dir.path().join("new.txt").exists());
}

#[gpui::test]
fn stash_prompt_escape_closes_diff_search_before_the_draft(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        crate::app::bind_text_input_keys_for_test(app);
        crate::app::bind_app_keys_for_test(app);
    });
    open_named_stash(&view, cx, StashSeed::All);
    cx.update(|window, app| {
        assert!(view.read(app).diff_shortcut_target(window, app).is_none());
    });
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    cx.simulate_keystrokes("secondary-f");
    wait_for_stash_control(cx, "diff_search_overlay");
    cx.update(|window, app| {
        let pane = view.read(app).diff_shortcut_target(window, app).unwrap();
        assert!(pane.read(app).diff_search_active);
    });
    cx.simulate_keystrokes("o n e escape");
    cx.run_until_parked();
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("diff_search_overlay").is_none());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(host.is_open());
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Mixed
        );
    });
    cx.simulate_keystrokes("escape");
    wait_for_stash_close(&view, cx);
    assert!(git(dir.path(), &["stash", "list"]).is_empty());
}

#[gpui::test]
fn stash_preview_and_detached_diff_keep_their_own_shortcuts(cx: &mut gpui::TestAppContext) {
    let (_dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_placement(crate::view::DiffPlacement::ExternalWindow, cx);
        });
    });
    store.dispatch(Msg::SelectDiff {
        repo_id,
        target: DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged),
    });
    drain_and_sync_store(&view, cx);
    let handle = cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .external_diff_window()
            .expect("detached diff")
    });
    let mut external = gpui::VisualTestContext::from_window(handle, cx);
    let target = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app))
    };
    let detached = target(&mut external).unwrap();
    open_named_stash(&view, cx, StashSeed::All);
    assert!(target(cx).is_none());
    assert_eq!(target(&mut external), Some(detached.clone()));

    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    let preview = target(cx).unwrap();
    assert_ne!(preview, detached);
    assert_eq!(target(&mut external), Some(detached));
    assert!(cx.debug_bounds("diff_search_toggle").is_some());
    assert!(cx.debug_bounds("diff_action_menu").is_some());
    assert!(cx.debug_bounds("diff_content_mode_header").is_some());
    assert!(cx.debug_bounds("diff_placement").is_none());
}

#[gpui::test]
fn stash_prompt_renders_shortcut_hints_and_separators(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("stash-shortcuts");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::StashPrompt(StashSeed::All),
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

    cx.debug_bounds("stash_cancel_hint")
        .expect("expected stash Cancel shortcut hint");
    cx.debug_bounds("stash_go_hint")
        .expect("expected stash Create shortcut hint");
    cx.debug_bounds("stash_cancel_end_slot_separator")
        .expect("expected stash Cancel shortcut separator");
    cx.debug_bounds("stash_go_end_slot_separator")
        .expect("expected stash Create shortcut separator");
}

#[gpui::test]
fn switching_repositories_dismisses_the_create_stash_prompt(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("stash-tab-switch");
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(PopoverKind::stash_all(), window, cx);
            view.popover_host.update(cx, |host, cx| {
                host.stash_message_input
                    .update(cx, |input, cx| input.set_text("wip", cx));
            });
            let mut state = (*view.state).clone();
            let mut other = state.repos[0].clone();
            other.id = RepoId(other.id.0 + 1);
            other.spec.workdir.push("other");
            state.active_repo = Some(other.id);
            state.repos.push(other);
            crate::view::test_support::push_test_state(view, Arc::new(state), cx);
        })
    });
    cx.update(|_, app| assert!(!view.read(app).popover_host.read(app).is_open()));
    assert!(repo.actions().is_empty());
}

#[gpui::test]
fn stash_prompt_enter_stashes_and_closes(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    store.dispatch(Msg::SelectDiff {
        repo_id,
        target: gitcomet_core::domain::DiffTarget::working_tree(
            "new.txt".into(),
            DiffArea::Unstaged,
        ),
    });
    wait_until("untracked preview", || {
        store.snapshot().repos[0].diff_state.diff_target.is_some()
    });
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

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
                    PopoverKind::StashPrompt(StashSeed::All).invoked_by("stash_btn".into()),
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
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("stash_btn"));
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.stash_message_input
                    .update(cx, |input, cx| input.set_text("wip", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    wait_for_stash_control(cx, "stash_check_1");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
    });
    cx.simulate_keystrokes("enter");
    wait_for_stash_close(&view, cx);
    wait_until("stashed preview to close", || {
        store.snapshot().repos[0].diff_state.diff_target.is_none()
    });
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, None);
    });

    let root = dir.path();
    assert!(git(root, &["status", "--porcelain"]).is_empty());
    assert_eq!(git(root, &["show", "stash@{0}^2:a.txt"]), b"base\nstaged\n");
    assert_eq!(
        git(root, &["show", "stash@{0}:a.txt"]),
        b"base\nstaged\none\ntwo\n"
    );
    assert_eq!(git(root, &["show", "stash@{0}^3:new.txt"]), b"untracked\n");
    assert!(git(root, &["stash", "list"]).ends_with(b"wip\n"));
}

#[gpui::test]
fn stash_prompt_combines_selected_hunks_lines_and_untracked_files(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Unstaged,
            paths: vec!["a.txt".into()].into(),
        },
    );
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Clear
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Checked
        );
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
    });
    click_debug_selector(cx, "stash_check_0");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_patch_4").is_none());
    cx.update(|_, app| {
        assert_eq!(
            view.read(app)
                .popover_host
                .read(app)
                .stash_file_state("a.txt"),
            CheckState::Clear
        )
    });
    click_debug_selector(cx, "stash_file_0");
    refresh_and_draw(cx);
    cx.update(|_, app| {
        assert_eq!(
            view.read(app).popover_host.read(app).stash_draft_error(),
            None
        )
    });
    wait_for_stash_control(cx, "stash_patch_7");
    assert!(cx.debug_bounds("diff_view_toggle").is_some());
    assert!(cx.debug_bounds("diff_search_toggle").is_some());
    click_debug_selector(cx, "stash_patch_7");
    cx.update(|_, app| {
        assert_eq!(
            view.read(app)
                .popover_host
                .read(app)
                .stash_file_state("a.txt"),
            CheckState::Mixed
        )
    });
    click_debug_selector(cx, "stash_file_2");
    wait_for_stash_control(cx, "stash_patch_4");
    click_debug_selector(cx, "stash_patch_4");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Checked
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Mixed
        );
    });
    click_debug_selector(cx, "stash_check_1");
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    let root = dir.path();
    assert_eq!(git(root, &["show", "stash@{0}^2:a.txt"]), b"base\nstaged\n");
    assert_eq!(
        git(root, &["show", "stash@{0}:a.txt"]),
        b"base\nstaged\none\n"
    );
    assert_eq!(git(root, &["show", "stash@{0}^3:new.txt"]), b"untracked\n");
    assert_eq!(git(root, &["show", ":a.txt"]), b"base\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"base\ntwo\n");
    assert!(!root.join("new.txt").exists());
}

#[gpui::test]
fn empty_stash_section_explains_why_select_all_is_disabled(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    git(dir.path(), &["restore", "--staged", "--", "a.txt"]);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    assert_eq!(
        crate::kit::test_support::hover_tooltip(cx, "stash_staged_all").as_deref(),
        Some("There are no staged files to select.")
    );
}

#[gpui::test]
fn stash_prompt_stashes_just_the_selected_section_without_opening_a_diff(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Staged,
            paths: vec!["a.txt".into()].into(),
        },
    );
    wait_until("validate staged selection", || {
        cx.run_until_parked();
        cx.update(|_, app| view.read(app).popover_host.read(app).can_submit_stash(app))
    });
    refresh_and_draw(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Checked
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Clear
        );
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    let root = dir.path();
    assert_eq!(git(root, &["show", "stash^2:a.txt"]), b"base\nstaged\n");
    assert_eq!(git(root, &["show", "stash:a.txt"]), b"base\nstaged\n");
    assert_eq!(git(root, &["show", ":a.txt"]), b"base\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"base\none\ntwo\n");
    assert!(root.join("new.txt").exists());
}

#[gpui::test]
fn stash_prompt_inline_rows_fill_the_viewport_from_the_first_frame(cx: &mut gpui::TestAppContext) {
    let (_dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_view_mode(crate::view::DiffViewMode::Inline, cx);
        });
    });
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    let renderer =
        cx.update(|window, app| view.read(app).diff_shortcut_target(window, app).unwrap());
    for frame in 0..2 {
        cx.update(|_, app| {
            use crate::view::{DiffTextRegion, DiffViewMode, rows};
            let scale = crate::ui_scale::UiScale::current(app);
            let pane = renderer.read(app);
            assert_eq!(pane.diff_view, DiffViewMode::Inline);
            let viewport = pane.diff_scroll.0.borrow().base_handle.bounds();
            let padding = rows::diff_canvas_row_horizontal_padding(scale.percent());
            for index in 0..4 {
                let text = &pane.diff_text_hitboxes[&(index, DiffTextRegion::Inline)];
                assert!(
                    (viewport.right() - text.bounds.right() - padding).abs() <= px(1.0),
                    "row {index} on frame {frame} must fill {viewport:?}, got {:?}",
                    text.bounds
                );
            }
        });
        refresh_and_draw(cx);
    }
}

#[gpui::test]
fn stash_prompt_section_checkboxes_and_split_diff_keep_partial_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    assert!(cx.debug_bounds("stash_untracked_all").is_none());
    click_debug_selector(cx, "stash_unstaged_all");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Clear
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Checked
        );
    });
    click_debug_selector(cx, "stash_check_0");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "diff_split");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_staged_all");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Clear
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Mixed
        );
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert!(host.can_submit_stash(app));
    });
    click_debug_selector(cx, "diff_inline");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    let root = dir.path();
    assert_eq!(git(root, &["show", "stash^2:a.txt"]), b"base\n");
    assert_eq!(git(root, &["show", "stash:a.txt"]), b"base\ntwo\n");
    assert_eq!(git(root, &["show", ":a.txt"]), b"base\nstaged\n");
    assert_eq!(
        fs::read(root.join("a.txt")).unwrap(),
        b"base\nstaged\none\n"
    );
    assert!(root.join("new.txt").exists());
}

#[gpui::test]
fn stash_prompt_split_view_selects_each_side_of_a_replacement(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    let path = dir.path().join("a.txt");
    fs::write(&path, "edited\nstaged\none\ntwo\n").unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_select_all");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_5");
    click_debug_selector(cx, "diff_split");
    wait_for_stash_control(cx, "stash_patch_6");
    let old = cx.debug_bounds("stash_patch_5").unwrap().origin;
    let new = cx.debug_bounds("stash_patch_6").unwrap().origin;
    assert_eq!(old.y, new.y);
    assert!(old.x < new.x);
    click_debug_selector(cx, "stash_patch_5");
    click_debug_selector(cx, "stash_patch_6");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Mixed
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Clear
        );
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(dir.path(), &["show", "stash:a.txt"]), b"edited\n");
    assert_eq!(git(dir.path(), &["show", ":a.txt"]), b"base\nstaged\n");
    assert_eq!(fs::read(path).unwrap(), b"base\nstaged\none\ntwo\n");
}

#[gpui::test]
fn stash_prompt_groups_and_sorts_without_losing_the_draft(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/z.txt"), "keep\n").unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    wait_for_stash_control(cx, "stash_check_2");
    click_debug_selector(cx, "stash_check_2");
    click_debug_selector(cx, "stash_unstaged_sort_button");
    wait_for_stash_control(cx, "picker_row_action_3");
    click_debug_selector(cx, "picker_row_action_3");
    refresh_and_draw(cx);
    assert!(
        cx.debug_bounds("stash_check_2").unwrap().origin.y
            < cx.debug_bounds("stash_check_1").unwrap().origin.y
    );
    assert!(
        cx.debug_bounds("stash_check_1").unwrap().origin.y
            < cx.debug_bounds("stash_check_0").unwrap().origin.y
    );
    click_debug_selector(cx, "stash_unstaged_layout_button");
    wait_for_stash_control(cx, "stash_unstaged_dir_2");
    click_debug_selector(cx, "stash_unstaged_dir_2");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_check_2").is_none());
    click_debug_selector(cx, "stash_unstaged_layout_button");
    wait_for_stash_control(cx, "stash_unstaged_group_5");
    click_debug_selector(cx, "stash_unstaged_group_5");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_check_1").is_none());
    assert!(cx.debug_bounds("stash_check_0").is_some());
    click_debug_selector(cx, "stash_unstaged_group_5");
    wait_for_stash_control(cx, "stash_check_2");
    click_debug_selector(cx, "stash_unstaged_sort_button");
    wait_for_stash_control(cx, "picker_row_action_2");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("picker_row_action_2").is_none());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(host.stash_file_state("src/z.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
    });
    click_debug_selector(cx, "stash_close");
    wait_for_stash_close(&view, cx);
    assert!(git(dir.path(), &["stash", "list"]).is_empty());
}

#[gpui::test]
fn stash_prompt_inherits_status_grouping_and_sort_without_changing_the_panel(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::rows::{CommitFileSort, FileListId};
    use crate::view::{FileListLayout, StatusSection};
    use gitcomet_state::model::{RepositoryFileSort, RepositoryPreferenceUpdate};

    let (dir, store, events, repo_id) = stash_store();
    fs::write(dir.path().join("z.txt"), "keep\n").unwrap();
    let source = FileListId::Status(StatusSection::CombinedUnstaged);
    store.dispatch(Msg::UpdateRepositoryPreference {
        repo_id,
        update: RepositoryPreferenceUpdate::FileSort {
            list: source.preference_key(),
            sort: RepositoryFileSort::PathDescending,
        },
    });
    wait_until("saved sort order", || {
        store.snapshot().repos[0]
            .shared_preferences
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot
                    .preferences
                    .file_sorts
                    .get(&source.preference_key())
                    == Some(&RepositoryFileSort::PathDescending)
            })
    });
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let details = cx.update(|window, app| {
        let _ = window.draw(app);
        let details = view.read(app).popover_host.read(app).details_pane.clone();
        details.update(app, |pane, cx| {
            pane.set_list_file_layout(repo_id, source, FileListLayout::Groups, cx);
            pane.file_controller(repo_id, source)
                .borrow_mut()
                .toggle_group(2);
        });
        details
    });
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Unstaged,
            paths: vec!["a.txt".into(), "new.txt".into()].into(),
        },
    );
    assert!(cx.debug_bounds("stash_check_0").is_none());
    assert!(cx.debug_bounds("stash_untracked_all").is_none());
    assert!(cx.debug_bounds("stash_unstaged_group_5").is_some());
    assert!(
        cx.debug_bounds("stash_check_2").unwrap().origin.y
            < cx.debug_bounds("stash_check_1").unwrap().origin.y
    );
    click_debug_selector(cx, "stash_unstaged_group_2");
    wait_for_stash_control(cx, "stash_check_0");
    click_debug_selector(cx, "stash_unstaged_sort_button");
    wait_for_stash_control(cx, "picker_row_action_2");
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("picker_row_action_2").is_none());
    assert!(
        cx.debug_bounds("stash_check_1").unwrap().origin.y
            < cx.debug_bounds("stash_check_2").unwrap().origin.y
    );
    click_debug_selector(cx, "stash_unstaged_layout_button");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Checked
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Clear
        );
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("z.txt"), CheckState::Clear);
        let pane = details.read(app);
        assert_eq!(
            pane.file_list_layout_for(repo_id, source),
            FileListLayout::Groups
        );
        assert_eq!(
            pane.file_list_sort_for(source),
            CommitFileSort::PathDescending
        );
        assert!(
            pane.file_controller(repo_id, source)
                .borrow()
                .collapsed_groups()[2]
        );
    });
    click_debug_selector(cx, "stash_close");
    wait_for_stash_close(&view, cx);
    assert!(git(dir.path(), &["stash", "list"]).is_empty());
}

#[gpui::test]
fn stash_prompt_keeps_line_choices_when_the_tracking_setting_changes(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::ChangeTrackingView;

    let (_dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_check_1");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    for mode in [
        ChangeTrackingView::SplitUntracked,
        ChangeTrackingView::Combined,
    ] {
        cx.update(|_, app| view.update(app, |view, cx| view.set_change_tracking_view(mode, cx)));
        cx.run_until_parked();
        refresh_and_draw(cx);
        assert_eq!(
            cx.debug_bounds("stash_untracked_all").is_some(),
            mode == ChangeTrackingView::SplitUntracked
        );
        assert!(cx.debug_bounds("stash_patch_7").is_some());
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
            assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
            assert_eq!(host.stash_message_input.read(app).text(), "part");
            assert!(host.can_submit_stash(app));
        });
    }
}

#[gpui::test]
fn stash_prompt_follows_the_split_panel_and_stashes_only_the_untracked_selection(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::rows::FileListId;
    use crate::view::{ChangeTrackingView, FileListLayout, StatusSection};

    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.sync_change_tracking_view(ChangeTrackingView::SplitUntracked, cx);
            host.details_pane.update(cx, |pane, cx| {
                pane.set_list_file_layout(
                    repo_id,
                    FileListId::Status(StatusSection::Untracked),
                    FileListLayout::Groups,
                    cx,
                );
            });
        });
    });
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Unstaged,
            paths: vec!["new.txt".into()].into(),
        },
    );
    assert!(cx.debug_bounds("stash_untracked_group_5").is_some());
    assert!(cx.debug_bounds("stash_unstaged_group_2").is_none());
    assert!(cx.debug_bounds("stash_unstaged_group_5").is_none());
    assert!(
        cx.debug_bounds("stash_untracked_all").unwrap().origin.y
            < cx.debug_bounds("stash_unstaged_all").unwrap().origin.y
    );
    click_debug_selector(cx, "stash_untracked_all");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
    });
    click_debug_selector(cx, "stash_untracked_all");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
    });
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "diff_search_toggle");
    assert!(cx.debug_bounds("diff_view_toggle").is_none());
    assert!(cx.debug_bounds("stash_patch_4").is_none());
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    let root = dir.path();
    assert_eq!(git(root, &["show", "stash^3:new.txt"]), b"untracked\n");
    assert!(!root.join("new.txt").exists());
    assert_eq!(git(root, &["show", ":a.txt"]), b"base\nstaged\n");
    assert_eq!(
        fs::read(root.join("a.txt")).unwrap(),
        b"base\nstaged\none\ntwo\n"
    );
}

#[gpui::test]
fn stash_prompt_keeps_the_draft_after_a_stale_file_and_retries_without_it(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_select_all");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert!(!host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_select_all");
    click_debug_selector(cx, "stash_file_1");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_patch_4").is_none());
    let root = dir.path();
    fs::write(root.join("new.txt"), "newer\n").unwrap();
    click_debug_selector(cx, "stash_go");
    wait_for_stash_control(cx, "stash_refresh");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(host.is_open());
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert!(
            host.stash_draft_error()
                .is_some_and(|error| error.contains("new.txt"))
        );
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
    });
    assert!(git(root, &["stash", "list"]).is_empty());
    assert_eq!(
        fs::read(root.join("a.txt")).unwrap(),
        b"base\nstaged\none\ntwo\n"
    );
    click_debug_selector(cx, "stash_check_1");
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(fs::read(root.join("new.txt")).unwrap(), b"newer\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"base\n");
}

#[gpui::test]
fn stash_prompt_validates_an_overlapping_section_before_opening_a_file(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, repo_id) = stash_store();
    fs::write(dir.path().join("a.txt"), "base\nreplaced\n").unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(
        &view,
        cx,
        StashSeed::Selected {
            repo_id,
            area: DiffArea::Unstaged,
            paths: vec!["a.txt".into()].into(),
        },
    );
    wait_for_stash_control(cx, "stash_selection_problem");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(!host.can_submit_stash(app));
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Unstaged),
            CheckState::Checked
        );
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Clear
        );
    });
    click_debug_selector(cx, "stash_staged_all");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_selection_problem").is_none());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert!(host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(
        git(dir.path(), &["show", "stash:a.txt"]),
        b"base\nreplaced\n"
    );
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"base\n");
    assert!(dir.path().join("new.txt").exists());
}

#[gpui::test]
fn stash_prompt_blocks_overlapping_edits_until_both_are_selected(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, _) = stash_store();
    fs::write(dir.path().join("a.txt"), "base\nreplaced\n").unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_check_1");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_4");
    click_debug_selector(cx, "stash_patch_4");
    wait_for_stash_control(cx, "stash_selection_problem");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
        assert!(!host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_check_0");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("stash_selection_problem").is_none());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert!(host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    let root = dir.path();
    assert_eq!(git(root, &["show", "stash^2:a.txt"]), b"base\nstaged\n");
    assert_eq!(git(root, &["show", "stash:a.txt"]), b"base\nreplaced\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"base\n");
    assert!(root.join("new.txt").exists());
}

#[gpui::test]
fn stash_prompt_enter_with_empty_input_does_not_close_or_stash(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("stash-empty-enter");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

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
                    PopoverKind::StashPrompt(StashSeed::All).invoked_by("stash_btn".into()),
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
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("stash_btn"));
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected Enter to respect the disabled Stash action when the message is empty"
    );
    cx.update(|_window, app| {
        let active_invoker = view
            .read(app)
            .active_context_menu_invoker
            .as_ref()
            .map(|id| id.as_ref());
        assert_eq!(active_invoker, Some("stash_btn"));
    });

    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected empty input to avoid stash actions"
    );
}
