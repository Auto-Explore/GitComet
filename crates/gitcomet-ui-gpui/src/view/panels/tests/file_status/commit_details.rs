//! Commit details: message links, signatures, text selection, input focus.

use super::*;

#[path = "commit_reword_bare.rs"]
mod reword_bare;
#[path = "commit_reword_lifecycle.rs"]
mod reword_lifecycle;

const FIXTURE_MESSAGE: &str = "subject";

/// A window showing one commit's details, its message input drawn.
fn commit_details_metadata_fixture(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<crate::view::GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(33);
    let commit_sha = "0123456789abcdef0123456789abcdef01234567";
    let parent_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-metadata-copy"));
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(commit_sha.into()));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(commit_sha.into()),
                    message: FIXTURE_MESSAGE.to_string(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".to_string(),
                    committed_at_unix: 0,
                    parent_ids: vec![gitcomet_core::domain::CommitId(parent_sha.into())],
                    files: vec![],
                },
            ));

            let next_state = app_state_with_repo(repo, repo_id);

            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let message = cx.update(|_window, app| {
        let input = details_message_input(&view, app);
        input.read(app).text().to_string()
    });
    assert_eq!(message, FIXTURE_MESSAGE);

    (view, cx)
}

/// The details message input, checked to be on screen so the tests act on a
/// drawn input.
fn drawn_details_message_input(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> gpui::Entity<components::TextInput> {
    assert!(
        cx.debug_bounds("commit_details_message_scroll_surface")
            .is_some(),
        "the message input must be drawn"
    );
    cx.update(|_window, app| details_message_input(view, app))
}

fn details_message_input(
    view: &gpui::Entity<crate::view::GitCometView>,
    app: &gpui::App,
) -> gpui::Entity<components::TextInput> {
    view.read(app)
        .details_pane
        .read(app)
        .commit_details_message_input
        .clone()
}

/// Selects the whole details message and checks it took.
fn select_details_message(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) {
    let input = drawn_details_message_input(cx, view);
    cx.update(|window, app| {
        input.update(app, |input, cx| input.select_all_text(window, cx));
    });
    assert_eq!(
        details_message_selection(cx, view),
        Some(FIXTURE_MESSAGE.to_string()),
        "precondition: the message input holds a selection"
    );
}

fn details_message_selection(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> Option<String> {
    cx.update(|_window, app| details_message_input(view, app).read(app).selected_text())
}

/// Any other surface taking the window's selection clears a text input's
/// highlight, not just another input. Stands in for the diff pane, the
/// terminal, and any future selectable surface.
#[gpui::test]
fn another_surface_taking_the_selection_clears_a_text_input(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);
    select_details_message(cx, &view);

    cx.update(|window, app| {
        let mut elsewhere = crate::text_selection_owner::SelectionOwnerToken::default();
        elsewhere.adopt(window, app);
    });
    cx.run_until_parked();

    assert_eq!(
        details_message_selection(cx, &view),
        None,
        "the input must drop its highlight once another surface owns the selection"
    );
}

/// The browser rule end to end: a real press on a surface that does not own the
/// selection collapses it. This is the counterpart to
/// `a_preserved_press_leaves_a_text_input_selection_alone` -- together they show
/// the capture-phase invalidator actually fires.
#[gpui::test]
fn an_ordinary_press_elsewhere_clears_a_text_input_selection(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);
    select_details_message(cx, &view);

    // Mid-window, clear of the titlebar and of any selectable text surface.
    let size = cx.update(|window, _app| window.viewport_size());
    let elsewhere = gpui::point(size.width * 0.5, size.height * 0.25);
    let message = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .expect("the message input is drawn");
    assert!(
        !message.contains(&elsewhere),
        "the press must land outside the input that owns the selection"
    );
    cx.simulate_mouse_move(elsewhere, None, gpui::Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: elsewhere,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();

    assert_eq!(
        details_message_selection(cx, &view),
        None,
        "a press outside the owning surface must collapse the selection"
    );
}

/// The overlay flag must fall back to closed on every dismiss path: one that
/// forgot would latch it on and disable click-away blur for the session.
#[gpui::test]
fn blur_still_works_after_a_stale_overlay_flag(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);

    let input = drawn_details_message_input(cx, &view);

    // Stand in for a dismiss path that forgot to clear the flag: no popover is
    // open, but the flag says one is. The next render must correct it.
    cx.update(|window, app| crate::text_selection_owner::set_overlay_open(window, true, app));
    cx.run_until_parked();
    draw_and_drain_test_window(cx);

    cx.update(|window, app| {
        let handle = input.read(app).focus_handle();
        handle.focus(window, app);
    });
    cx.run_until_parked();

    let size = cx.update(|window, _app| window.viewport_size());
    let sidebar = gpui::point(size.width * 0.05, size.height * 0.5);
    cx.simulate_mouse_move(sidebar, None, gpui::Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: sidebar,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();

    assert!(
        cx.update(|window, app| !input.read(app).focus_handle().is_focused(window)),
        "a stale overlay flag must be corrected by render, so blur still works"
    );
}

/// A selection-neutral gesture -- a scrollbar drag, a splitter -- must leave the
/// highlight alone even though it is a press outside the owning surface.
#[gpui::test]
fn a_preserved_press_leaves_a_text_input_selection_alone(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);
    select_details_message(cx, &view);

    // The titlebar, a real `preserve` site -- dragging the window is chrome,
    // not content. Pressed for real so the whole capture/bubble/resolve chain
    // runs, exactly as in the clearing test above.
    let titlebar = gpui::point(gpui::px(2.0), gpui::px(2.0));
    cx.simulate_mouse_move(titlebar, None, gpui::Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: titlebar,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();

    assert_eq!(
        details_message_selection(cx, &view),
        Some(FIXTURE_MESSAGE.to_string()),
        "a preserved press must not collapse the selection"
    );
}

/// Wait for the store worker to apply the selection a reveal dispatched.
///
/// GPUI's executor does not drive the store's worker thread, so
/// `run_until_parked` can return before `Msg::SelectCommit` has been reduced.
fn wait_for_store_selected_commit(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    expected: &str,
) {
    super::super::shortcuts::wait_until(cx, "store to select the revealed commit", |cx| {
        cx.update(|_window, app| {
            view.read(app)
                .store
                .snapshot()
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .and_then(|repo| repo.history_state.selected_commit.as_ref())
                .is_some_and(|id| id.as_ref() == expected)
        })
    });
}

/// Click inside a commit-details text input and report which menu, if any, the
/// popover host opened for it.
fn click_commit_details_link(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    click: gpui::Point<Pixels>,
    click_count: usize,
) -> Option<PopoverKind> {
    simulate_counted_click(cx, click, click_count);
    cx.run_until_parked();
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    })
}

/// The first point inside the commit message, which every fixture below puts a
/// link at.
fn commit_details_message_link_point(cx: &mut gpui::VisualTestContext) -> gpui::Point<Pixels> {
    let bounds = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .expect("expected commit details message bounds");
    point(bounds.left() + px(4.0), bounds.top() + px(8.0))
}

/// Show a single commit whose message is `message`, so its links can be clicked.
fn show_commit_details_message(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
    workdir: &str,
    message: &str,
) {
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new(workdir));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![gitcomet_core::domain::Commit {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                    summary: "current".into(),
                    author: "Alice".into(),
                    time: std::time::SystemTime::UNIX_EPOCH,
                }],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: message.to_string(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                }));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

/// The message scrolls inside a container capped at
/// `COMMIT_DETAILS_MESSAGE_MAX_HEIGHT_PX`; selecting a commit used to shape
/// every line of its message anyway, which on long pull-request descriptions
/// made that frame take 30-70 ms.
#[gpui::test]
fn selecting_a_commit_shapes_only_the_visible_part_of_a_long_message(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let message: String = std::iter::once("Long pull request\n\n".to_string())
        .chain((0..400).map(|line| format!("Body line {line} explains one more detail.\n")))
        .collect();

    let _ = gitcomet_ui_kit::test_support::take_wrapped_lines_shaped();
    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(43),
        "/tmp/repo-commit-message-long",
        &message,
    );
    let shaped = gitcomet_ui_kit::test_support::take_wrapped_lines_shaped();

    let bounds = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .expect("expected commit details message bounds");
    assert!(
        bounds.size.height
            <= px(crate::view::commit_message_text::COMMIT_DETAILS_MESSAGE_MAX_HEIGHT_PX + 1.0)
    );
    assert!(
        (1..=60).contains(&shaped),
        "a 402-line message in a {:?} tall container shaped {shaped} lines",
        bounds.size.height
    );
}

#[gpui::test]
fn commit_details_message_url_click_opens_the_web_link_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(41),
        "/tmp/repo-commit-message-url",
        "https://example.com/issues/42 is fixed",
    );

    let link = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, link, 1);
    assert!(
        matches!(
            popover,
            Some(PopoverKind::WebLinkMenu { ref url, .. })
                if url.as_ref() == "https://example.com/issues/42"
        ),
        "clicking a URL should open the same menu the markdown preview shows, got {popover:?}"
    );

    // The same menu the markdown preview offers, entry for entry.
    assert!(
        cx.debug_bounds("context_menu_open_in_web_browser")
            .is_some(),
        "expected an entry that opens the link"
    );
    assert!(
        cx.debug_bounds("context_menu_copy_link_address").is_some(),
        "expected an entry that copies the address"
    );

    // Reached from the details pane, so closing it must not hand the keyboard
    // to the diff panel the way a preview link does.
    cx.update(|_window, app| {
        assert!(
            !view
                .read(app)
                .popover_host
                .read(app)
                .popover_opened_from_diff_panel_for_tests(),
            "a commit message is not a diff-panel invoker"
        );
    });

    // The menu hangs off the link's own box, not off the row or the panel, so
    // it opens flush under the words it describes.
    cx.update(|_window, app| {
        let anchor = view
            .read(app)
            .popover_host
            .read(app)
            .popover_anchor_bounds_for_tests()
            .expect("a link menu anchors on the link's box");
        let details_pane = view.read(app).details_pane.clone();
        let expected = details_pane
            .read(app)
            .commit_details_message_input
            .read(app)
            .hotspot_bounds(&(0.."https://example.com/issues/42".len()))
            .expect("expected bounds for the link");
        assert_eq!(anchor, expected);
        assert!(anchor.contains(&link), "the click landed inside that box");
    });
}

#[gpui::test]
fn commit_details_message_mailto_click_opens_the_web_link_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(42),
        "/tmp/repo-commit-message-mailto",
        "mailto:maintainer@example.com reported this",
    );

    let link = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, link, 1);
    assert!(
        matches!(
            popover,
            Some(PopoverKind::WebLinkMenu { ref url, .. })
                if url.as_ref() == "mailto:maintainer@example.com"
        ),
        "clicking a mailto link should open the link menu, got {popover:?}"
    );
}

/// The message that motivated the stricter commit-id rules, end to end: build
/// ids, a Gerrit change id and URL path segments all used to linkify as commits.
#[gpui::test]
fn commit_details_message_trailers_do_not_linkify_as_commits(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(43),
        "/tmp/repo-commit-message-trailers",
        concat!(
            "Cr-Original-Build-Id: 8674534147806418049\n",
            "Change-Id: I7a5d480873e839444e4e188ffa87f9c635e2fb81\n",
        ),
    );

    let link = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, link, 1);
    assert!(
        popover.is_none(),
        "a build id is not a commit id, so clicking it should open nothing, got {popover:?}"
    );
}

/// A Chromium PGO roll: two build artifacts whose names are built out of two
/// full-length hashes each. Every one of them used to linkify.
#[gpui::test]
fn commit_details_message_filename_hashes_do_not_linkify_as_commits(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(44),
        "/tmp/repo-commit-message-profdata",
        concat!(
            "Roll Chrome Mac PGO profile from ",
            "chrome-mac-7922-1785736271-37240ae8aae5f01fc00cbf0b7ea19b73826e0dba",
            "-d9e99b2bafcc6df3c2a5bf803fcb5483d33dbdd0.profdata to ",
            "chrome-mac-7922-1785755104-c2eee60da6765f60eca833b7c5c0d85ddcbc2940",
            "-551a1e94b700524e479bd2d64ccaf8cdb71d43a6.profdata",
        ),
    );

    cx.update(|_window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let links = details_pane
            .read(app)
            .commit_details_message_link_menu
            .read(app)
            .links_for_tests();
        assert!(
            links.is_empty(),
            "hashes joined into a filename are not commit ids, got {links:?}"
        );
    });
}

#[gpui::test]
fn commit_details_message_sha_click_menu_navigate_reveals_referenced_commit(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(34);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    let target_sha = "89abcdef0123456789abcdef0123456789abcdef";
    let target_sha_upper = target_sha.to_ascii_uppercase();

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-message-sha"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(current_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "current".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(target_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "target".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                ],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: format!("{target_sha_upper} fixes the regression"),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                },
            ));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let link = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, link, 1);
    assert!(
        matches!(
            popover,
            Some(PopoverKind::CommitShaLinkMenu {
                ref commit_id,
                ..
            }) if commit_id.as_ref() == target_sha
        ),
        // The message spells the SHA in upper case; the link resolves to the
        // lower-case id the repository uses.
        "clicking a commit id should open its menu, got {popover:?}"
    );

    let reveal_bounds = cx
        .debug_bounds("context_menu_reveal_commit")
        .expect("expected reveal commit entry");
    simulate_counted_click(cx, reveal_bounds.center(), 1);
    cx.run_until_parked();
    wait_for_store_selected_commit(cx, &view, repo_id, target_sha);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        let selected = view
            .read(app)
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.history_state.selected_commit.as_ref());
        let expected = gitcomet_core::domain::CommitId(target_sha.into());
        assert_eq!(selected, Some(&expected));
    });
}

/// Only the link opens a menu. Clicking the prose beside it must leave the
/// popover host alone, otherwise every caret placement would raise a menu.
#[gpui::test]
fn commit_details_message_click_beside_a_sha_opens_no_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(36);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    let target_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-message-hover-close"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(current_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "current".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(target_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "target".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                ],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: format!("{target_sha} fixes the regression"),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                }));
            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let bounds = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .expect("expected commit details message bounds");
    // The SHA occupies the head of the line; " fixes the regression" follows it.
    let link = commit_details_message_link_point(cx);
    let sha_end = cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_details_message_input
            .read(app)
            .hotspot_bounds(&(0..target_sha.len()))
            .expect("the SHA is laid out")
            .right()
    });
    let beside_link = point(sha_end + px(24.0), link.y);
    assert!(
        beside_link.x < bounds.right(),
        "the point past the SHA has to stay inside the message"
    );

    let popover = click_commit_details_link(cx, &view, beside_link, 1);
    assert!(
        popover.is_none(),
        "clicking plain message text should open no menu, got {popover:?}"
    );

    // …and the link itself still does, so the point above was not simply outside
    // the input.
    let popover = click_commit_details_link(cx, &view, link, 1);
    assert!(
        matches!(popover, Some(PopoverKind::CommitShaLinkMenu { ref commit_id, .. })
            if commit_id.as_ref() == target_sha),
        "clicking the commit id should open its menu, got {popover:?}"
    );
}

#[gpui::test]
fn commit_details_message_sha_retained_details_are_inert_after_selection_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(38);
    let retained_sha = "0123456789abcdef0123456789abcdef01234567";
    let selected_sha = "fedcba9876543210fedcba9876543210fedcba98";
    let target_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo =
                opening_repo_state(repo_id, Path::new("/tmp/repo-retained-commit-details-sha"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(retained_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "retained".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(selected_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "selected".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                    gitcomet_core::domain::Commit {
                        id: gitcomet_core::domain::CommitId(target_sha.into()),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "target".into(),
                        author: "Alice".into(),
                        time: std::time::SystemTime::UNIX_EPOCH,
                    },
                ],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(selected_sha.into()));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(retained_sha.into()),
                    message: format!("{target_sha} should not reveal from retained details"),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                },
            ));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let bounds = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .expect("expected retained commit details message bounds");
    let hover = point(bounds.left() + px(4.0), bounds.top() + px(8.0));
    cx.simulate_mouse_move(hover, None, Modifiers::default());
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(301));
    cx.run_until_parked();
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        let selected = view
            .read(app)
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.history_state.selected_commit.as_ref());
        let expected = gitcomet_core::domain::CommitId(selected_sha.into());
        assert_eq!(selected, Some(&expected));
    });
    let popover = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        popover.is_none(),
        "expected retained details to stay inert, got {popover:?}"
    );
}

/// Opening the menu is not the same as acting on it: the click itself must not
/// move the history, only offer to.
#[gpui::test]
fn commit_details_message_sha_click_opens_the_menu_without_navigating(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(35);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    let target_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo =
                opening_repo_state(repo_id, Path::new("/tmp/repo-commit-message-sha-select"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![gitcomet_core::domain::Commit {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                    summary: "current".into(),
                    author: "Alice".into(),
                    time: std::time::SystemTime::UNIX_EPOCH,
                }],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: format!("{target_sha} fixes the regression"),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                },
            ));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let click = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, click, 1);
    assert!(
        matches!(popover, Some(PopoverKind::CommitShaLinkMenu { ref commit_id, .. })
            if commit_id.as_ref() == target_sha),
        "expected the commit link menu, got {popover:?}"
    );

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert_eq!(
            pane.commit_details_message_input.read(app).selected_text(),
            None
        );
        let selected = view
            .read(app)
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.history_state.selected_commit.as_ref());
        let expected = gitcomet_core::domain::CommitId(current_sha.into());
        assert_eq!(selected, Some(&expected));
    });
}

/// Selecting the words of a link has to keep working, so only a plain click
/// follows it — a double click is a word selection like anywhere else.
#[gpui::test]
fn commit_details_message_sha_double_click_selects_instead_of_opening_the_menu(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(41);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    let target_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo =
                opening_repo_state(repo_id, Path::new("/tmp/repo-commit-message-sha-focus"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![gitcomet_core::domain::Commit {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                    summary: "current".into(),
                    author: "Alice".into(),
                    time: std::time::SystemTime::UNIX_EPOCH,
                }],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: format!("{target_sha} fixes the regression"),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                },
            ));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let click = commit_details_message_link_point(cx);
    let popover = click_commit_details_link(cx, &view, click, 2);
    assert!(
        popover.is_none(),
        "a double click on a link should select its text, not open a menu, got {popover:?}"
    );

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert_eq!(
            pane.commit_details_message_input
                .read(app)
                .selected_text()
                .as_deref(),
            Some(target_sha),
            "the double click should have selected the whole commit id"
        );
    });
}

/// Copying a whole subject or paragraph is a triple click, as in a browser;
/// the rest of the message stays out of it.
#[gpui::test]
fn commit_details_message_triple_click_selects_the_line(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let subject = "Fix the regression in the parser";
    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(4301),
        "/tmp/repo-commit-message-triple-click",
        &format!("{subject}\n\nThe body explains why."),
    );

    let click = commit_details_message_link_point(cx);
    for click_count in 1..=3 {
        let popover = click_commit_details_link(cx, &view, click, click_count);
        assert!(popover.is_none(), "plain text opens no menu");
    }

    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert_eq!(
            pane.commit_details_message_input
                .read(app)
                .selected_text()
                .as_deref(),
            Some(subject),
            "the triple click should have selected the subject line alone"
        );
    });
}

/// The parent can sit far below the selected commit; following it must
/// scroll the history to its row, not just select it off screen.
#[gpui::test]
fn commit_card_parent_click_selects_and_scrolls_to_the_parent(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(39);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";
    let parent_sha = "89abcdef0123456789abcdef0123456789abcdef";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-parent-hover-menu"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            let commit = |id: String, summary: String| gitcomet_core::domain::Commit {
                id: gitcomet_core::domain::CommitId(id.into()),
                parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                summary: summary.into(),
                author: "Alice".into(),
                time: std::time::SystemTime::UNIX_EPOCH,
            };
            let mut commits = vec![commit(current_sha.into(), "current".into())];
            commits.extend((0..158).map(|ix| commit(format!("{ix:040x}"), format!("filler {ix}"))));
            commits.push(commit(parent_sha.into(), "parent".into()));
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits,
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: "subject".into(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![gitcomet_core::domain::CommitId(parent_sha.into())],
                    files: vec![],
                }));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let parent_bounds = cx
        .debug_bounds("commit_card_parent")
        .expect("expected the parent chip in the commit card");
    simulate_counted_click(cx, parent_bounds.center(), 1);
    cx.run_until_parked();
    wait_for_store_selected_commit(cx, &view, repo_id, parent_sha);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        let selected = view
            .read(app)
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.history_state.selected_commit.as_ref());
        let expected = gitcomet_core::domain::CommitId(parent_sha.into());
        assert_eq!(selected, Some(&expected));
    });
    draw_and_drain_test_window(cx);
    let offset_y = cx.update(|_window, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .history_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .y
    });
    assert!(
        offset_y < px(-0.5),
        "the history must scroll down to the parent's row, offset {offset_y:?}"
    );
}

/// A window showing one commit with a parent, for the card's SHA chips.
fn commit_card_chip_fixture(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<crate::view::GitCometView>,
    &mut gpui::VisualTestContext,
) {
    commit_card_fixture_with_parents(cx, &[CHIP_PARENT_SHA])
}

fn commit_card_fixture_with_parents<'a>(
    cx: &'a mut gpui::TestAppContext,
    parents: &[&str],
) -> (
    gpui::Entity<crate::view::GitCometView>,
    &'a mut gpui::VisualTestContext,
) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(41);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-card-chips"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into()));
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into()),
                    message: "subject".into(),
                    author_name: "Alice Example-Lastname".into(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: parents
                        .iter()
                        .map(|sha| gitcomet_core::domain::CommitId((*sha).into()))
                        .collect(),
                    files: vec![],
                }));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    draw_and_drain_test_window(cx);
    (view, cx)
}

const CHIP_COMMIT_SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const CHIP_PARENT_SHA: &str = "89abcdef0123456789abcdef0123456789abcdef";
const CHIP_SECOND_PARENT_SHA: &str = "fedcba9876543210fedcba9876543210fedcba98";
const CHIP_THIRD_PARENT_SHA: &str = "00112233445566778899aabbccddeeff00112233";

#[gpui::test]
fn commit_card_octopus_merge_shows_every_parent_in_order(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_fixture_with_parents(
        cx,
        &[
            CHIP_PARENT_SHA,
            CHIP_SECOND_PARENT_SHA,
            CHIP_THIRD_PARENT_SHA,
        ],
    );
    let chips = [
        "commit_card_parent",
        "commit_card_parent_2",
        "commit_card_parent_3",
    ]
    .map(|chip| cx.debug_bounds(chip).expect(chip));
    for pair in chips.windows(2) {
        let (earlier, later) = (pair[0], pair[1]);
        assert!(
            later.left() >= earlier.right() || later.top() >= earlier.bottom(),
            "parents must follow Git's order: {earlier:?} then {later:?}"
        );
    }
    assert!(cx.debug_bounds("commit_card_parent_4").is_none());

    for (chip, tooltip) in [
        ("commit_card_parent", "Go to parent commit"),
        ("commit_card_parent_2", "Go to parent 2"),
        ("commit_card_parent_3", "Go to parent 3"),
    ] {
        let bounds = cx.debug_bounds(chip).expect(chip);
        cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
        crate::view::test_support::wait_for_native_tooltip(cx);
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
            Some(tooltip.to_string()),
            "{chip}"
        );
    }
}

#[gpui::test]
fn commit_card_second_parent_click_reveals_that_parent(cx: &mut gpui::TestAppContext) {
    let (view, cx) =
        commit_card_fixture_with_parents(cx, &[CHIP_PARENT_SHA, CHIP_SECOND_PARENT_SHA]);
    let repo_id = gitcomet_state::model::RepoId(41);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            let commit = |sha: &str| gitcomet_core::domain::Commit {
                id: gitcomet_core::domain::CommitId(sha.into()),
                parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                summary: sha.into(),
                author: "Alice".into(),
                time: std::time::SystemTime::UNIX_EPOCH,
            };
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: [CHIP_COMMIT_SHA, CHIP_PARENT_SHA, CHIP_SECOND_PARENT_SHA]
                    .map(commit)
                    .into(),
                next_cursor: None,
            }));
            repo.history_state.log_rev += 1;
            let state = Arc::new(state);
            this.store.replace_snapshot_for_test(Arc::clone(&state));
            push_test_state(this, state, cx);
        });
    });
    draw_and_drain_test_window(cx);

    let bounds = cx
        .debug_bounds("commit_card_parent_2")
        .expect("expected the second parent chip");
    simulate_counted_click(cx, bounds.center(), 1);
    cx.run_until_parked();
    wait_for_store_selected_commit(cx, &view, repo_id, CHIP_SECOND_PARENT_SHA);
}

#[gpui::test]
fn commit_card_single_parent_commit_has_one_parent_chip(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = commit_card_chip_fixture(cx);
    assert!(cx.debug_bounds("commit_card_parent").is_some());
    assert!(cx.debug_bounds("commit_card_parent_2").is_none());
}

#[gpui::test]
fn commit_card_sha_click_copies_the_full_sha_and_says_so(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let sha_bounds = cx
        .debug_bounds("commit_card_sha")
        .expect("expected the SHA chip in the commit card");
    simulate_counted_click(cx, sha_bounds.center(), 1);
    draw_and_drain_test_window(cx);

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("0123456789abcdef0123456789abcdef01234567".to_string())
    );
    let toasts = cx.update(|_window, app| {
        let view = view.read(app);
        view.toast_host.read(app).toasts_for_tests(app)
    });
    assert_eq!(
        toasts,
        vec![(
            components::ToastKind::Success,
            "Commit 01234567 copied to clipboard".to_string()
        )]
    );
}

#[gpui::test]
fn commit_card_chevrons_open_the_commit_menu_for_their_sha(cx: &mut gpui::TestAppContext) {
    let (view, cx) =
        commit_card_fixture_with_parents(cx, &[CHIP_PARENT_SHA, CHIP_SECOND_PARENT_SHA]);
    // Only the shown commit's own menu offers editing its message.
    for (menu, sha, edit_message) in [
        ("commit_card_sha_menu", CHIP_COMMIT_SHA, true),
        ("commit_card_parent_menu", CHIP_PARENT_SHA, false),
        ("commit_card_parent_menu_2", CHIP_SECOND_PARENT_SHA, false),
    ] {
        let bounds = cx.debug_bounds(menu).expect(menu);
        simulate_counted_click(cx, bounds.center(), 1);
        draw_and_drain_test_window(cx);
        let kind =
            cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
        assert_eq!(
            kind,
            Some(PopoverKind::CommitShaLinkMenu {
                repo_id: gitcomet_state::model::RepoId(41),
                commit_id: gitcomet_core::domain::CommitId(sha.into()),
                edit_message,
            }),
            "{menu}"
        );
        cx.update(|_window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.close_popover(cx));
        });
        draw_and_drain_test_window(cx);
    }
}

/// While the card still shows the previous commit, its menus must not act on
/// it: Reveal there would undo the selection the user just made.
#[gpui::test]
fn commit_card_chevrons_are_inert_while_the_card_is_stale(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == gitcomet_state::model::RepoId(41))
                .expect("fixture repo");
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(CHIP_PARENT_SHA.into()));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);
    for menu in ["commit_card_sha_menu", "commit_card_parent_menu"] {
        let bounds = cx.debug_bounds(menu).expect(menu);
        simulate_counted_click(cx, bounds.center(), 1);
        draw_and_drain_test_window(cx);
        let kind =
            cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
        assert_eq!(kind, None, "{menu} opened a menu for the previous commit");
    }
}

#[gpui::test]
fn commit_card_root_commit_has_no_parent_chip(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = gitcomet_state::model::RepoId(40);
    let current_sha = "0123456789abcdef0123456789abcdef01234567";

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-parent-dash-hover"));
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.head_branch = Loadable::Ready("main".into());
            repo.status = Loadable::Ready(gitcomet_core::domain::RepoStatus::default().into());
            repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
                commits: vec![gitcomet_core::domain::Commit {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                    summary: "current".into(),
                    author: "Alice".into(),
                    time: std::time::SystemTime::UNIX_EPOCH,
                }],
                next_cursor: None,
            }));
            repo.history_state.log_rev = 1;
            repo.history_state.selected_commit =
                Some(gitcomet_core::domain::CommitId(current_sha.into()));
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: gitcomet_core::domain::CommitId(current_sha.into()),
                    message: "subject".into(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".into(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![],
                }));

            let next_state = app_state_with_repo(repo, repo_id);
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(
        cx.debug_bounds("commit_card_parent").is_none(),
        "a root commit has no parent chip to click"
    );
}

/// A press on something that takes no focus of its own must still blur a
/// focused input, the way clicking page background does in a browser.
#[gpui::test]
fn clicking_outside_a_focused_input_blurs_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);

    let input = drawn_details_message_input(cx, &view);
    cx.update(|window, app| {
        let handle = input.read(app).focus_handle();
        handle.focus(window, app);
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, app| input.read(app).focus_handle().is_focused(window)),
        "precondition: the input is focused"
    );

    let heading = cx.debug_bounds("commit_details_heading").unwrap().center();
    cx.simulate_mouse_move(heading, None, gpui::Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: heading,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();

    assert!(
        cx.update(|window, app| !input.read(app).focus_handle().is_focused(window)),
        "a press on a surface that takes no focus must still blur the input"
    );
    // The press lands in the details pane, which takes focus itself, so
    // Cmd/Ctrl-F opens this pane's file filter rather than the main pane's.
    assert!(
        cx.update(|window, app| view
            .read(app)
            .details_pane
            .read(app)
            .contains_focus(window, app)),
        "the details pane holds focus after the press"
    );
}

/// ...but a selection-neutral gesture must not. Dragging a scrollbar or the
/// titlebar while typing is not "clicking away".
#[gpui::test]
fn a_preserved_press_does_not_blur_a_focused_input(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_details_metadata_fixture(cx);

    let input = drawn_details_message_input(cx, &view);
    cx.update(|window, app| {
        let handle = input.read(app).focus_handle();
        handle.focus(window, app);
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, app| input.read(app).focus_handle().is_focused(window)),
        "precondition: the input is focused"
    );

    // The titlebar: a real `preserve` site.
    let titlebar = gpui::point(gpui::px(2.0), gpui::px(2.0));
    cx.simulate_mouse_move(titlebar, None, gpui::Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: titlebar,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();

    assert!(
        cx.update(|window, app| input.read(app).focus_handle().is_focused(window)),
        "dragging the window must not blur the input being typed in"
    );
}

#[gpui::test]
fn commit_details_shows_a_badge_for_a_verified_signature(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = commit_details_signature_fixture(
        cx,
        Some(test_signature(gitcomet_core::domain::SignatureStatus::Good)),
    );

    assert!(
        cx.debug_bounds("commit_details_signature_badge").is_some(),
        "a verified commit should render the signature badge"
    );
}

#[gpui::test]
fn commit_details_shows_a_badge_for_a_bad_signature(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = commit_details_signature_fixture(
        cx,
        Some(test_signature(gitcomet_core::domain::SignatureStatus::Bad)),
    );

    assert!(
        cx.debug_bounds("commit_details_signature_badge").is_some(),
        "a bad signature must be surfaced, not hidden"
    );
}

#[gpui::test]
fn commit_details_shows_no_badge_without_a_signature_verdict(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = commit_details_signature_fixture(cx, None);

    assert!(
        cx.debug_bounds("commit_details_signature_badge").is_none(),
        "an unsigned or unverifiable commit must render no badge"
    );
}

#[gpui::test]
fn commit_links_cancel_cross_link_and_outside_releases(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let first_url = "https://example.com/a";
    let second_url = "https://example.com/b";
    show_commit_details_message(
        cx,
        &view,
        gitcomet_state::model::RepoId(174),
        "/tmp/commit_link_cancellation",
        &format!("{first_url}\n{second_url}"),
    );
    let [first, second] = cx.update(|_, app| {
        let input = view
            .read(app)
            .details_pane
            .read(app)
            .commit_details_message_input
            .read(app);
        let second_start = first_url.len() + 1;
        [
            0..first_url.len(),
            second_start..second_start + second_url.len(),
        ]
        .map(|range| input.hotspot_bounds(&range).unwrap().center())
    });
    let bounds = cx
        .debug_bounds("commit_details_message_scroll_surface")
        .unwrap();
    let outside = point(bounds.left() - px(8.0), bounds.top() + px(8.0));
    for (from, to) in [(first, second), (first, outside), (outside, first)] {
        cx.simulate_event(MouseDownEvent {
            position: from,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: to,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
        });
        draw_and_drain_test_window(cx);
        cx.update(|_, app| {
            assert!(
                !view.read(app).popover_host.read(app).is_open(),
                "only a press and release on the same link can open its menu"
            )
        });
    }
    let menu = click_commit_details_link(cx, &view, first, 1);
    assert!(
        matches!(menu, Some(PopoverKind::WebLinkMenu { ref url, .. }) if url.as_ref() == first_url)
    );
}

/// Chips arrive after the list (with line stats), so the row must pick them
/// up from the snapshot and the details pane must repaint for them.
#[gpui::test]
fn status_row_shows_large_file_chip_for_managed_paths(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(7431);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_large_file_chip",
        std::process::id()
    ));

    let push = |cx: &mut gpui::VisualTestContext, with_chip: bool| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, &workdir);
                set_test_file_status(
                    &mut repo,
                    std::path::PathBuf::from("art/hero.psd"),
                    gitcomet_core::domain::FileStatusKind::Modified,
                    gitcomet_core::domain::DiffArea::Unstaged,
                );
                if with_chip {
                    let mut files = gitcomet_core::large_files::UncommittedLargeFiles::default();
                    files.unstaged.insert(
                        std::path::PathBuf::from("art/hero.psd"),
                        gitcomet_core::large_files::LargeFileState {
                            pointer: gitcomet_core::large_files::LargeFilePointer::Lfs(
                                gitcomet_core::lfs::LfsPointer {
                                    oid: gitcomet_core::lfs::LfsOid([3; 32]),
                                    size: 42,
                                },
                            ),
                            in_local_store: Some(false),
                            worktree: Some(gitcomet_core::large_files::LargeFileWorktree::Pointer),
                            lockable: false,
                        },
                    );
                    repo.uncommitted_large_files = Arc::new(files);
                    repo.large_files_rev = 1;
                }
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
        draw_and_drain_test_window(cx);
    };

    push(cx, false);
    assert!(
        cx.debug_bounds("status_row_large_file_0").is_none(),
        "plain rows carry no chip"
    );
    push(cx, true);
    assert!(
        cx.debug_bounds("status_row_large_file_0").is_some(),
        "managed rows show the chip once their state arrives"
    );
}

/// Frames caused elsewhere must not re-render the cached details pane. The
/// commit link menus used to notify on every `sync`, which the details render
/// calls, so after its first re-render the pane re-rendered on every frame
/// (5 -> 15 renders over these 10 frames).
#[gpui::test]
fn commit_details_pane_ignores_unrelated_frames(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (view, cx) = commit_details_metadata_fixture(cx);
    // One legitimate re-render, as any status publication causes: the menus
    // are tracked by the window from here on.
    cx.update(|_window, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |_, cx| cx.notify());
    });
    for _ in 0..3 {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    let render_count = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| view.read(app).details_pane.read(app).render_count)
    };
    let before = render_count(cx);

    for _ in 0..5 {
        cx.update(|_window, app| {
            let sidebar = view.read(app).sidebar_pane.clone();
            sidebar.update(app, |_, cx| cx.notify());
        });
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }

    assert_eq!(
        render_count(cx),
        before,
        "an unrelated frame re-rendered the details pane"
    );
}

/// Frames caused elsewhere must not re-render the cached details pane while
/// its file list truncates paths. The list's path alignment group reset
/// whenever the uniform list's measure pass and its visible rows, or rows of
/// different widths (a binary file has no stat column), took turns, so the
/// anchor never resolved and each frame's layout notified the pane again
/// (5 -> 15 renders over these 10 frames).
#[gpui::test]
fn commit_file_list_with_truncated_paths_ignores_unrelated_frames(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    cx.simulate_resize(gpui::size(px(900.0), px(700.0)));
    let repo_id = gitcomet_state::model::RepoId(36);
    let commit_id =
        gitcomet_core::domain::CommitId("0123456789abcdef0123456789abcdef01234567".into());
    let file = |path: &str, stats: Option<(u32, u32)>| {
        let mut change = gitcomet_core::domain::CommitFileChange::new(
            path.into(),
            gitcomet_core::domain::FileStatusKind::Modified,
        );
        change.line_stats.additions = stats.map(|(added, _)| added);
        change.line_stats.deletions = stats.map(|(_, removed)| removed);
        change
    };
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-mixed-widths"));
            repo.history_state.selected_commit = Some(commit_id.clone());
            repo.history_state.commit_details = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::CommitDetails {
                    id: commit_id.clone(),
                    message: "subject".to_string(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".to_string(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![
                        file(
                            "assets/some/deeply/nested/directory/structure/image_resource.png",
                            None,
                        ),
                        file(
                            "src/some/deeply/nested/directory/structure/with/a/long/module_name.rs",
                            Some((12, 3)),
                        ),
                        file(
                            "tests/another/deeply/nested/directory/structure/integration_case.rs",
                            Some((1, 1)),
                        ),
                    ],
                },
            ));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |_, cx| cx.notify());
    });
    for _ in 0..3 {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    let render_count = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| view.read(app).details_pane.read(app).render_count)
    };
    let before = render_count(cx);
    for _ in 0..5 {
        cx.update(|_window, app| {
            let sidebar = view.read(app).sidebar_pane.clone();
            sidebar.update(app, |_, cx| cx.notify());
        });
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    let snapshot = cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .commit_files_path_alignment_group
            .snapshot_for_test()
    });
    assert_eq!(
        render_count(cx),
        before,
        "an unrelated frame re-rendered the details pane; alignment {snapshot:?}"
    );
}

const REWORD_HEAD_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";
const REWORD_OLDER_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const REWORD_ROOT_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn reword_commit_id(sha: &str) -> gitcomet_core::domain::CommitId {
    gitcomet_core::domain::CommitId(sha.into())
}

/// A repo whose history is root <- older <- HEAD, showing `selected`'s
/// details. `dirty` leaves an unstaged change in the worktree.
fn rewordable_repo(
    repo_id: gitcomet_state::model::RepoId,
    selected: &str,
    message: &str,
    dirty: bool,
) -> gitcomet_state::model::RepoState {
    let commit = |sha: &str, parents: &[&str]| gitcomet_core::domain::Commit {
        id: reword_commit_id(sha),
        parent_ids: parents
            .iter()
            .map(|parent| reword_commit_id(parent))
            .collect(),
        summary: sha[..1].into(),
        author: "Alice".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    };
    let commits = vec![
        commit(REWORD_HEAD_SHA, &[REWORD_OLDER_SHA]),
        commit(REWORD_OLDER_SHA, &[REWORD_ROOT_SHA]),
        commit(REWORD_ROOT_SHA, &[]),
    ];
    let parent_ids = commits
        .iter()
        .find(|commit| commit.id.as_ref() == selected)
        .map(|commit| commit.parent_ids.iter().cloned().collect())
        .unwrap_or_default();

    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-reword"));
    repo.open = Loadable::Ready(());
    repo.detached_head_commit = Some(reword_commit_id(REWORD_HEAD_SHA));
    let unstaged = if dirty {
        vec![gitcomet_core::domain::FileStatus {
            path: "src/lib.rs".into(),
            kind: gitcomet_core::domain::FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]
    } else {
        Vec::new()
    };
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(Vec::new()),
            unstaged: Arc::new(unstaged),
        }
        .into(),
    );
    repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
        commits,
        next_cursor: None,
    }));
    repo.history_state.log_rev = 1;
    repo.history_state.selected_commit = Some(reword_commit_id(selected));
    repo.history_state.commit_details =
        Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
            id: reword_commit_id(selected),
            message: message.to_string(),
            author_name: "Alice".to_string(),
            author_email: "alice@example.com".to_string(),
            authored_at_unix: 0,
            committed_at: "2026-03-08 12:34:56 +0200".into(),
            committed_at_unix: 0,
            parent_ids,
            files: vec![],
        }));
    repo.prepare_commit_reword_position_for_test();
    repo
}

fn show_rewordable_commit(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    mut repo: gitcomet_state::model::RepoState,
) {
    repo.prepare_commit_reword_position_for_test();
    let next_state = app_state_with_repo(repo.clone(), repo.id);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.store
                .replace_snapshot_for_test(Arc::clone(&next_state));
            push_test_state(this, next_state, cx);
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

/// Opens the message editor the way a user does: the commit card's menu,
/// then "Edit commit message".
fn open_commit_reword_from_menu(cx: &mut gpui::VisualTestContext) {
    click_selector(cx, "commit_card_sha_menu");
    click_selector(cx, "context_menu_edit_commit_message");
}

fn click_selector(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    simulate_counted_click(cx, center, 1);
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

fn reword_draft_text(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> Option<String> {
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_reword.as_ref().map(|_| {
            pane.commit_reword_message_editor
                .read(app)
                .text(app)
                .to_string()
        })
    })
}

#[test]
fn commit_reword_blocker_explains_ineligible_commits() {
    let repo_id = gitcomet_state::model::RepoId(61);
    let details = |repo: &gitcomet_state::model::RepoState| match &repo.history_state.commit_details
    {
        Loadable::Ready(details) => Arc::clone(details),
        _ => unreachable!(),
    };
    let blocker = |repo: &gitcomet_state::model::RepoState| {
        let mut repo = repo.clone();
        repo.prepare_commit_reword_position_for_test();
        crate::view::panels::commit_reword_blocker(&repo, &details(&repo))
    };

    // HEAD can be amended over local changes; an older commit needs a clean
    // worktree for its rebase.
    assert_eq!(
        blocker(&rewordable_repo(repo_id, REWORD_HEAD_SHA, "c", true)),
        None
    );
    assert_eq!(
        blocker(&rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false)),
        None
    );
    assert_eq!(
        blocker(&rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", true)),
        Some("Commit or stash your changes to edit an older commit's message")
    );
    assert_eq!(
        blocker(&rewordable_repo(repo_id, REWORD_ROOT_SHA, "a", false)),
        Some("The root commit's message can only be edited while it is HEAD")
    );

    let mut busy = rewordable_repo(repo_id, REWORD_HEAD_SHA, "c", false);
    busy.local_actions_in_flight = 1;
    assert_eq!(
        blocker(&busy),
        Some("Finish the running Git operation to edit this commit's message")
    );

    // Amending and rebasing both need a working tree.
    let mut bare = rewordable_repo(repo_id, REWORD_HEAD_SHA, "c", false);
    bare.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
    bare.head_commit = Some(reword_commit_id(REWORD_HEAD_SHA));
    assert_eq!(
        blocker(&bare),
        Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE)
    );

    // HEAD can be amended even as a merge; an older merge cannot be replayed.
    let with_extra_parent = |mut repo: gitcomet_state::model::RepoState| {
        if let Loadable::Ready(details) = &mut repo.history_state.commit_details {
            Arc::make_mut(details)
                .parent_ids
                .push(reword_commit_id(REWORD_ROOT_SHA));
        }
        repo
    };
    assert_eq!(
        blocker(&with_extra_parent(rewordable_repo(
            repo_id,
            REWORD_HEAD_SHA,
            "c",
            false
        ))),
        None
    );
    assert_eq!(
        blocker(&with_extra_parent(rewordable_repo(
            repo_id,
            REWORD_OLDER_SHA,
            "b",
            false
        ))),
        Some("A merge commit's message can only be edited while it is HEAD")
    );

    let mut elsewhere = rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false);
    elsewhere.detached_head_commit =
        Some(reword_commit_id("dddddddddddddddddddddddddddddddddddddddd"));
    assert_eq!(
        blocker(&elsewhere),
        Some("Only commits in the current branch's loaded history can be edited")
    );

    // Untracked files don't stop the rebase; staged changes and an unknown
    // status do.
    let with_status = |staged: Vec<gitcomet_core::domain::FileStatus>,
                       unstaged: Vec<gitcomet_core::domain::FileStatus>| {
        let mut repo = rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false);
        repo.status = Loadable::Ready(
            gitcomet_core::domain::RepoStatus {
                staged: Arc::new(staged),
                unstaged: Arc::new(unstaged),
            }
            .into(),
        );
        repo
    };
    let file = |kind| gitcomet_core::domain::FileStatus {
        path: "notes.txt".into(),
        kind,
        conflict: None,
        submodule: None,
    };
    assert_eq!(
        blocker(&with_status(
            vec![],
            vec![file(gitcomet_core::domain::FileStatusKind::Untracked)]
        )),
        None
    );
    assert_eq!(
        blocker(&with_status(
            vec![file(gitcomet_core::domain::FileStatusKind::Added)],
            vec![]
        )),
        Some("Commit or stash your changes to edit an older commit's message")
    );
    let mut unknown = rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false);
    unknown.status = Loadable::NotLoaded;
    assert_eq!(blocker(&unknown), Some("Loading the working tree status…"));
    let mut failed = rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false);
    failed.status = Loadable::Error("status failed".into());
    assert_eq!(
        blocker(&failed),
        Some("The working tree status couldn't be loaded")
    );
    // HEAD is amended without touching the worktree, so it needs no status.
    let mut head_unknown = rewordable_repo(repo_id, REWORD_HEAD_SHA, "c", false);
    head_unknown.status = Loadable::NotLoaded;
    assert_eq!(blocker(&head_unknown), None);

    // Without a rebase, only running operations and the way down from HEAD
    // still matter.
    let in_place = |mut repo: gitcomet_state::model::RepoState| {
        repo.reword.in_place = true;
        repo
    };
    for repo in [
        rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", true),
        rewordable_repo(repo_id, REWORD_ROOT_SHA, "a", false),
        with_extra_parent(rewordable_repo(repo_id, REWORD_OLDER_SHA, "b", false)),
        unknown,
        bare.clone(),
    ] {
        assert_eq!(blocker(&in_place(repo)), None);
    }
    // A conversion drops the request, whatever Git could do.
    let mut converting = in_place(bare);
    converting.bare_mode_conversion = gitcomet_state::model::BareModeConversionState::Converting;
    assert_eq!(
        blocker(&converting),
        Some("Wait for bare mode conversion to finish.")
    );
    assert_eq!(
        blocker(&in_place(busy)),
        Some("Finish the running Git operation to edit this commit's message")
    );
    assert_eq!(
        blocker(&in_place(elsewhere)),
        Some("Only commits in the current branch's loaded history can be edited")
    );
}

/// `rewordable_repo` on branch `main`, tracking `origin/main` with `ahead`
/// commits the upstream lacks.
fn tracked_rewordable_repo(
    repo_id: gitcomet_state::model::RepoId,
    selected: &str,
    ahead: usize,
) -> gitcomet_state::model::RepoState {
    let mut repo = rewordable_repo(repo_id, selected, "Subject", false);
    repo.detached_head_commit = None;
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: "main".into(),
        target: reword_commit_id(REWORD_HEAD_SHA),
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        divergence: Some(gitcomet_core::domain::UpstreamDivergence { ahead, behind: 2 }),
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.prepare_commit_reword_position_for_test();
    repo
}

#[test]
fn commit_reword_availability_reports_published_commits() {
    let repo_id = gitcomet_state::model::RepoId(64);
    let published = |selected: &str, ahead: usize| {
        let repo = tracked_rewordable_repo(repo_id, selected, ahead);
        let Loadable::Ready(details) = &repo.history_state.commit_details else {
            unreachable!()
        };
        crate::view::panels::commit_reword_availability(&repo, details).published_on
    };
    // HEAD is published once the branch is not ahead, even while behind.
    assert_eq!(
        published(REWORD_HEAD_SHA, 0).as_deref(),
        Some("origin/main")
    );
    assert_eq!(published(REWORD_HEAD_SHA, 1), None);
    // The older commit is one step down: published unless two commits are ahead.
    assert_eq!(
        published(REWORD_OLDER_SHA, 1).as_deref(),
        Some("origin/main")
    );
    assert_eq!(published(REWORD_OLDER_SHA, 2), None);
    // Without an upstream there is nothing to warn about.
    let repo = rewordable_repo(repo_id, REWORD_HEAD_SHA, "Subject", false);
    let Loadable::Ready(details) = &repo.history_state.commit_details else {
        unreachable!()
    };
    assert_eq!(
        crate::view::panels::commit_reword_availability(&repo, details).published_on,
        None
    );
}

#[gpui::test]
fn editing_a_commit_message_prefills_it_and_cancel_restores_the_view(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let message = "Older subject\n\nThe body explains it.";
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(
            gitcomet_state::model::RepoId(62),
            REWORD_OLDER_SHA,
            message,
            false,
        ),
    );
    assert!(cx.debug_bounds("commit_reword_editor").is_none());

    open_commit_reword_from_menu(cx);
    assert_eq!(reword_draft_text(cx, &view).as_deref(), Some(message));
    assert!(cx.debug_bounds("commit_reword_editor").is_some());
    assert!(cx.debug_bounds("commit_reword_update").is_some());
    cx.update(|window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert!(
            pane.commit_reword_message_editor
                .read(app)
                .focus_handle(app)
                .is_focused(window),
            "the editor takes focus"
        );
    });

    // Cancel discards the edit and brings the message back.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword_message_editor
                    .update(cx, |input, cx| input.set_text("Changed", cx));
            });
        });
        let _ = window.draw(app);
    });
    click_selector(cx, "commit_reword_cancel");
    assert_eq!(reword_draft_text(cx, &view), None);
    assert!(cx.debug_bounds("commit_reword_editor").is_none());
    assert!(
        cx.debug_bounds("commit_details_message_scroll_surface")
            .is_some()
    );

    // Escape in the editor cancels too, and editing again starts over.
    open_commit_reword_from_menu(cx);
    assert_eq!(reword_draft_text(cx, &view).as_deref(), Some(message));
    cx.simulate_keystrokes("escape");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert_eq!(reword_draft_text(cx, &view), None);

    // Selecting another commit discards the draft.
    open_commit_reword_from_menu(cx);
    assert!(reword_draft_text(cx, &view).is_some());
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(
            gitcomet_state::model::RepoId(62),
            REWORD_HEAD_SHA,
            "Head subject",
            false,
        ),
    );
    assert_eq!(reword_draft_text(cx, &view), None);
}

/// The editor shows a message without a blank second line with one added;
/// that alone is not an edit to submit.
#[gpui::test]
fn reword_of_a_message_the_editor_reshapes_waits_for_an_edit(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(64);
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(repo_id, REWORD_HEAD_SHA, "Fix\nbody\n", true),
    );
    open_commit_reword_from_menu(cx);
    let submittable = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let pane = view.read(app).details_pane.read(app);
            pane.commit_reword.as_ref().map(|draft| draft.submittable)
        })
    };
    assert_eq!(
        reword_draft_text(cx, &view).as_deref(),
        Some("Fix\n\nbody\n")
    );
    assert_eq!(submittable(cx), Some(false), "nothing was edited yet");

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword_message_editor
                    .update(cx, |editor, cx| editor.set_text("Fix\n\nbetter body", cx));
            });
        });
        let _ = window.draw(app);
    });
    assert_eq!(submittable(cx), Some(true));
}

/// A bare repository has no working tree for a rebase, so the commit's menu
/// offers the edit only where Git needs none.
#[gpui::test]
fn a_bare_repository_edits_a_message_only_without_a_rebase(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(65);
    let bare = |in_place: bool| {
        let mut repo = rewordable_repo(repo_id, REWORD_OLDER_SHA, "Older subject", false);
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
        repo.head_commit = Some(reword_commit_id(REWORD_HEAD_SHA));
        repo.reword.in_place = in_place;
        repo
    };
    let edit_refusal = |cx: &mut gpui::VisualTestContext| {
        let kind = PopoverKind::CommitShaLinkMenu {
            repo_id,
            commit_id: reword_commit_id(REWORD_OLDER_SHA),
            edit_message: true,
        };
        let model = cx.update(|_window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.context_menu_model(&kind, cx))
        });
        model
            .expect("the commit's menu")
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    ..
                } if label.as_ref() == "Edit commit message" => Some(disabled_reason.clone()),
                _ => None,
            })
            .expect("the edit entry")
    };

    show_rewordable_commit(cx, &view, bare(false));
    assert_eq!(
        edit_refusal(cx).as_deref(),
        Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE)
    );

    show_rewordable_commit(cx, &view, bare(true));
    assert_eq!(edit_refusal(cx), None);
    open_commit_reword_from_menu(cx);
    assert_eq!(
        reword_draft_text(cx, &view).as_deref(),
        Some("Older subject")
    );
}

#[gpui::test]
fn updating_a_commit_message_dispatches_the_reword(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(63);
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(repo_id, REWORD_HEAD_SHA, "Head subject", true),
    );
    // Test windows start without the app's key bindings.
    cx.update(|_window, app| {
        app.clear_key_bindings();
        crate::app::bind_text_input_keys_for_test(app);
    });
    open_commit_reword_from_menu(cx);
    assert!(
        cx.debug_bounds("commit_reword_published_warning").is_none(),
        "a commit without an upstream is not published"
    );

    // An unchanged message is not submitted.
    let ops_rev_before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    cx.simulate_keystrokes("secondary-enter");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id),
        ops_rev_before,
        "an unchanged message must not dispatch"
    );

    // Draining ran the store's own loads against a repository the test backend
    // never opened; put the shown commit back. The draft survives: it is the
    // same commit.
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(repo_id, REWORD_HEAD_SHA, "Head subject", true),
    );
    let ops_rev_before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword_message_editor
                    .update(cx, |input, cx| input.set_text("Better subject\n", cx));
            });
        });
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert!(pane.commit_reword.is_some(), "the draft is kept");
        assert!(
            pane.commit_reword_message_editor
                .read(app)
                .focus_handle(app)
                .is_focused(window),
            "the editor keeps focus"
        );
    });
    cx.simulate_keystrokes("secondary-enter");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id) > ops_rev_before,
        "secondary-enter in the editor must dispatch the reword"
    );
    // The test backend opens no repository, so the command fails at once;
    // the failure keeps the edit for another try.
    let summary = cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.feedback.command_log.last())
            .map(|entry| entry.summary.clone())
    });
    assert!(
        summary
            .as_deref()
            .is_some_and(|summary| summary.starts_with("Edit commit message failed")),
        "{summary:?}"
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });
    assert_eq!(
        reword_draft_text(cx, &view).as_deref(),
        Some("Better subject")
    );
}

fn reword_failures_logged(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    repo_id: gitcomet_state::model::RepoId,
) -> usize {
    cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map_or(0, |repo| {
                repo.feedback
                    .command_log
                    .iter()
                    .filter(|entry| entry.summary.starts_with("Edit commit message failed"))
                    .count()
            })
    })
}

#[gpui::test]
fn updating_a_published_commit_asks_to_confirm_and_submits_once(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(65);
    show_rewordable_commit(
        cx,
        &view,
        tracked_rewordable_repo(repo_id, REWORD_HEAD_SHA, 0),
    );
    cx.update(|_window, app| {
        app.clear_key_bindings();
        crate::app::bind_text_input_keys_for_test(app);
    });
    open_commit_reword_from_menu(cx);
    assert!(
        cx.debug_bounds("commit_reword_published_warning").is_some(),
        "editing a pushed commit warns about the force push"
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword_message_editor
                    .update(cx, |input, cx| input.set_text("Better subject", cx));
            });
        });
        let _ = window.draw(app);
    });
    let confirming = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let pane = view.read(app).details_pane.read(app);
            pane.commit_reword
                .as_ref()
                .is_some_and(|draft| draft.confirming.is_some())
        })
    };

    // The first submit only asks for confirmation.
    let ops_rev_before = crate::view::test_support::repo_ops_rev(&view, cx, repo_id);
    cx.simulate_keystrokes("secondary-enter");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(
        crate::view::test_support::repo_ops_rev(&view, cx, repo_id),
        ops_rev_before,
        "a published commit must not be rewritten without confirmation"
    );
    assert!(confirming(cx));

    // Editing the message withdraws the confirmation.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword_message_editor
                    .update(cx, |input, cx| input.set_text("Best subject", cx));
            });
        });
        let _ = window.draw(app);
    });
    assert!(!confirming(cx));

    // Asked and confirmed: one dispatch, however often it is submitted.
    show_rewordable_commit(
        cx,
        &view,
        tracked_rewordable_repo(repo_id, REWORD_HEAD_SHA, 0),
    );
    cx.simulate_keystrokes("secondary-enter");
    assert!(confirming(cx));
    cx.simulate_keystrokes("secondary-enter");
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        assert!(
            pane.commit_reword
                .as_ref()
                .is_some_and(|draft| draft.submitting.is_some())
        );
    });
    cx.simulate_keystrokes("secondary-enter");
    click_selector(cx, "commit_reword_update");
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(reword_failures_logged(cx, &view, repo_id), 1);

    // Once the command has finished the edit can be submitted again.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        let draft = pane
            .commit_reword
            .as_ref()
            .expect("the failure keeps the edit");
        assert_eq!(draft.submitting, None);
        assert_eq!(
            pane.commit_reword_message_editor.read(app).text(app),
            "Best subject"
        );
    });
}

/// Typed request status controls submission, independently of presentation
/// logs, unrelated operations, and a rebase that remains paused.
#[gpui::test]
fn a_submitted_message_edit_waits_for_its_retry_and_not_for_a_paused_rebase(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = gitcomet_state::model::RepoId(66);
    show_rewordable_commit(
        cx,
        &view,
        rewordable_repo(repo_id, REWORD_OLDER_SHA, "Older subject", false),
    );
    open_commit_reword_from_menu(cx);
    let request_id = gitcomet_state::model::RewordRequestId::new();
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.commit_reword.as_mut().unwrap().submitting =
                    Some(crate::view::CommitRewordSubmission { request_id });
                pane.commit_reword_message_editor
                    .update(cx, |input, cx| input.set_read_only(true, cx));
            });
        });
    });
    let submitting = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .details_pane
                .read(app)
                .commit_reword
                .as_ref()
                .is_some_and(|draft| draft.submitting.is_some())
        })
    };
    let failed_with = |status: gitcomet_state::model::RewordStatus| {
        let mut repo = rewordable_repo(repo_id, REWORD_OLDER_SHA, "Older subject", false);
        repo.rebase_in_progress = Loadable::Ready(true);
        repo.local_actions_in_flight = 1;
        repo.reword.revision = if status.is_pending() { 1 } else { 2 };
        Arc::make_mut(&mut repo.reword.requests).insert(
            request_id,
            gitcomet_state::model::RewordRequest::new(
                reword_commit_id(REWORD_OLDER_SHA),
                "New".into(),
                status,
            ),
        );
        app_state_with_repo(repo, repo_id)
    };

    for (status, still_submitting) in [
        (
            gitcomet_state::model::RewordStatus::AwaitingAuthentication,
            true,
        ),
        (gitcomet_state::model::RewordStatus::Failed, false),
    ] {
        let state = failed_with(status);
        cx.update(|window, app| {
            view.update(app, |this, cx| push_test_state(this, state, cx));
            let _ = window.draw(app);
        });
        assert_eq!(
            submitting(cx),
            still_submitting,
            "request status: {status:?}"
        );
        assert_eq!(
            cx.update(|_, app| view
                .read(app)
                .details_pane
                .read(app)
                .commit_reword_message_editor
                .read(app)
                .input()
                .read(app)
                .is_read_only()),
            still_submitting
        );
    }
    assert!(
        cx.update(|_window, app| view
            .read(app)
            .details_pane
            .read(app)
            .commit_reword
            .is_some()),
        "a failure keeps the edit"
    );
}

/// A narrow pane moves the badges under the author rather than squeezing
/// the name and date out of view; a wide one keeps them on one row.
#[gpui::test]
fn commit_card_badges_wrap_below_the_author_when_narrow(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let mut layout_at = |width: f32| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.details_width = px(width);
                cx.notify();
            });
        });
        draw_and_drain_test_window(cx);
        let author = cx
            .debug_bounds("commit_card_author")
            .expect("expected the author block");
        let sha = cx
            .debug_bounds("commit_card_sha")
            .expect("expected the SHA chip");
        (author, sha)
    };

    let (author, sha) = layout_at(700.0);
    assert!(
        sha.top() < author.bottom(),
        "wide: the SHA chip shares the author's row, author {author:?}, sha {sha:?}"
    );

    let (author, sha) = layout_at(260.0);
    assert!(
        sha.top() >= author.bottom(),
        "narrow: the SHA chip moves below the author, author {author:?}, sha {sha:?}"
    );
}

/// Local branches, overlapping remote names and tags can share a flat name.
/// Only the clicked badge owns the menu, and the tag has none.
#[gpui::test]
fn commit_card_same_named_badges_open_independent_branch_menus(cx: &mut gpui::TestAppContext) {
    use crate::test_support::painted_control_quads as paint;

    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    let target = gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "origin/team/feature".into(),
                target: target.clone(),
                upstream: Some(gitcomet_core::domain::Upstream {
                    remote: "origin".into(),
                    branch: "team/feature".into(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            }]));
            repo.remote_branches = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "team/feature".into(),
                    target: target.clone(),
                },
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin/team".into(),
                    name: "feature".into(),
                    target: target.clone(),
                },
            ]));
            repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
                name: "origin/team/feature".into(),
                target: target.clone(),
                created: None,
            }]));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);

    let local = "commit_card_ref_badge_local:origin/team/feature";
    let remote = "commit_card_ref_badge_remote:origin:team/feature";
    let nested = "commit_card_ref_badge_remote:origin/team:feature";
    assert!(
        cx.debug_bounds("commit_card_ref_badge_tag:origin/team/feature")
            .is_some()
    );
    for (menu, badge, sibling, expected) in [
        (
            "commit_card_ref_menu_local:origin/team/feature",
            local,
            remote,
            crate::view::branch_sidebar::BranchMenuTarget::local("origin/team/feature"),
        ),
        (
            "commit_card_ref_menu_remote:origin:team/feature",
            remote,
            nested,
            crate::view::branch_sidebar::BranchMenuTarget::remote("origin", "team/feature"),
        ),
        (
            "commit_card_ref_menu_remote:origin/team:feature",
            nested,
            remote,
            crate::view::branch_sidebar::BranchMenuTarget::remote("origin/team", "feature"),
        ),
    ] {
        let theme = cx.update(|_, app| AppTheme::current(app));
        let resting = paint(cx, badge);
        let other = paint(cx, sibling);
        let surface = crate::view::lane_colors::chip_surface(theme);
        assert!(
            resting.iter().any(|(fill, _)| *fill == surface.into())
                && resting
                    .iter()
                    .any(|(_, border)| *border == theme.colors.stroke.default.into()),
            "{badge} uses the neutral card surface and border, got {resting:?}"
        );
        let bounds = cx.debug_bounds(menu).expect(menu);
        simulate_counted_click(cx, bounds.center(), 1);
        draw_and_drain_test_window(cx);
        let kind =
            cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
        assert_eq!(
            kind,
            Some(PopoverKind::BranchMenu {
                repo_id,
                target: expected,
            }),
            "{menu}"
        );
        let open = paint(cx, badge);
        assert_eq!(paint(cx, sibling), other, "{sibling} stayed closed");
        let active = crate::theme::composite_over(surface, theme.active_overlay());
        assert!(
            open.iter().any(|(fill, _)| *fill == active.into())
                && open
                    .iter()
                    .any(|(_, border)| *border == theme.colors.stroke.default.into()),
            "{badge} stays neutral while its menu is open, got {open:?}"
        );
        cx.update(|_window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.close_popover(cx));
        });
        draw_and_drain_test_window(cx);
        assert_eq!(paint(cx, badge), resting, "{badge} after dismissal");
    }
    assert!(
        cx.debug_bounds("commit_card_ref_menu_tag:origin/team/feature")
            .is_none(),
        "a tag badge has no branch menu"
    );
}

#[gpui::test]
fn commit_card_lists_four_refs_with_head_and_the_default_branch_first(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    let target = gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_width = px(700.0);
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            let branch = |name: &str| gitcomet_core::domain::Branch {
                name: name.into(),
                target: target.clone(),
                upstream: (name == "main").then(|| gitcomet_core::domain::Upstream {
                    remote: "origin".into(),
                    branch: "main".into(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            };
            repo.branches = Loadable::Ready(Arc::new(
                ["alpha", "beta", "feature", "main"]
                    .into_iter()
                    .map(branch)
                    .collect(),
            ));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "main".into(),
                    target: target.clone(),
                }]));
            repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                name: "origin".into(),
                url: None,
                default_branch: Some("main".into()),
            }]));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);

    let mut previous = None;
    for name in [
        "commit_card_ref_badge_local:main",
        "commit_card_ref_badge_remote:origin:main",
        "commit_card_ref_badge_local:alpha",
        "commit_card_ref_badge_local:beta",
    ] {
        let bounds = cx.debug_bounds(name).expect(name);
        let (left, right, top) = (bounds.left(), bounds.right(), bounds.top());
        if let Some((prev_right, prev_top)) = previous {
            assert!(
                top > prev_top || left >= prev_right,
                "{name} follows the preceding ref"
            );
        }
        previous = Some((right, top));
    }
    for selector in [
        "commit_card_ref_badge_alpha:no-upstream",
        "commit_card_upstream_menu_alpha",
        "commit_card_upstream_arrow_main",
        "commit_card_ref_badge_main:upstream",
    ] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "{selector} must be absent"
        );
    }
    let toggle = |cx: &mut gpui::VisualTestContext| {
        let bounds = cx
            .debug_bounds("commit_card_refs_toggle")
            .expect("the +N toggle");
        simulate_counted_click(cx, bounds.center(), 1);
        draw_and_drain_test_window(cx);
    };

    let last = "commit_card_ref_badge_local:feature";
    assert!(cx.debug_bounds(last).is_none(), "the fifth ref is folded");
    toggle(cx);
    assert!(cx.debug_bounds(last).is_some(), "+1 shows the fifth ref");
    toggle(cx);
    assert!(cx.debug_bounds(last).is_none(), "Show less folds it back");
}

#[gpui::test]
fn commit_card_divider_only_shows_when_refs_share_a_line_with_parents(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) =
        commit_card_fixture_with_parents(cx, &[CHIP_PARENT_SHA, CHIP_SECOND_PARENT_SHA]);
    let (mut beside_parents, mut starting_a_line) = (0, 0);
    for width in (300..=520).step_by(10) {
        show_card_branches(cx, &view, &["main", "feature"], width as f32);
        let bounds = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            cx.debug_bounds(selector).expect(selector)
        };
        let row = bounds(cx, "commit_card_ref_row");
        let parent = bounds(cx, "commit_card_parent_2");
        let divider = bounds(cx, "commit_card_refs_divider");
        let main = bounds(cx, "commit_card_ref_badge_local:main");
        if (main.center().y - parent.center().y).abs() < px(1.0) {
            beside_parents += 1;
            assert!(
                divider.left() >= parent.right() && divider.right() <= main.left(),
                "{width}px pane: the rule divides the parent from main, \
                 parent {parent:?}, rule {divider:?}, main {main:?}"
            );
        } else {
            starting_a_line += 1;
            assert!(
                divider.right() <= row.left(),
                "{width}px pane: main starts a line, so the row clips the rule, \
                 row {row:?}, rule {divider:?}"
            );
        }
    }
    assert!(
        beside_parents > 0 && starting_a_line > 0,
        "the widths cover both layouts: {beside_parents} beside the parent, \
         {starting_a_line} starting a line"
    );
}

#[gpui::test]
fn commit_card_shows_a_shared_remote_once_and_omits_off_commit_tracking(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    let target = gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into());
    let branch = |name: &str, upstream: &str| gitcomet_core::domain::Branch {
        name: name.into(),
        target: target.clone(),
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: upstream.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let mut ahead = branch("ahead", "ahead");
    ahead.divergence = Some(gitcomet_core::domain::UpstreamDivergence {
        ahead: 2,
        behind: 1,
    });
    let branches = vec![branch("dev", "dev"), branch("work", "dev"), ahead];
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_width = px(700.0);
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            repo.branches = Loadable::Ready(Arc::new(branches));
            repo.remote_branches = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "ahead".into(),
                    target: gitcomet_core::domain::CommitId("e".repeat(40).into()),
                },
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "dev".into(),
                    target: target.clone(),
                },
            ]));
            repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                name: "origin".into(),
                url: None,
                default_branch: None,
            }]));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);

    for badge in [
        "commit_card_ref_badge_local:dev",
        "commit_card_ref_badge_local:work",
        "commit_card_ref_badge_local:ahead",
        "commit_card_ref_badge_remote:origin:dev",
    ] {
        assert!(
            cx.debug_bounds(badge).is_some(),
            "{badge} points at this commit"
        );
    }
    for selector in [
        "commit_card_ref_badge_remote:origin:ahead",
        "commit_card_ref_badge_ahead:upstream",
        "commit_card_upstream_arrow_ahead",
        "commit_card_ref_divergence_ahead_icons/arrow_up.svg",
        "commit_card_ref_divergence_ahead_icons/arrow_down.svg",
        "commit_card_refs_toggle",
    ] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "{selector} is not a ref on this commit"
        );
    }
}

/// A branch name wider than the card ends in an ellipsis inside the card,
/// chevron included, and hovering it shows the whole name.
#[gpui::test]
fn commit_card_long_branch_badges_truncate_inside_the_card(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    let target = gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into());
    let branch = "claude/gitcomet-child-processes-with-a-name-far-wider-than-the-card";
    let remote = format!("origin/{branch}");
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_width = px(320.0);
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: branch.into(),
                target: target.clone(),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            }]));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: branch.into(),
                    target: target.clone(),
                }]));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);

    let card = cx
        .debug_bounds("commit_details_card")
        .expect("expected the commit card");
    for (key, name) in [
        (format!("local:{branch}"), branch),
        (format!("remote:origin:{branch}"), remote.as_str()),
    ] {
        let label: &'static str = Box::leak(format!("commit_card_ref_{key}").into_boxed_str());
        let menu: &'static str = Box::leak(format!("commit_card_ref_menu_{key}").into_boxed_str());
        let label_bounds = cx.debug_bounds(label).expect(label);
        let menu_bounds = cx.debug_bounds(menu).expect(menu);
        assert!(
            label_bounds.left() >= card.left() && menu_bounds.right() <= card.right(),
            "{name}: the badge stays inside the card, card {card:?}, \
             label {label_bounds:?}, chevron {menu_bounds:?}"
        );
        assert!(
            menu_bounds.size.width > px(0.0),
            "{name}: the chevron keeps its width, chevron {menu_bounds:?}"
        );

        cx.simulate_mouse_move(label_bounds.center(), None, gpui::Modifiers::default());
        crate::view::test_support::wait_for_native_tooltip(cx);
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
            Some(name.to_string()),
            "{name}: hovering the truncated badge names the whole branch"
        );
    }
}

/// Shows the branches in `names`, all pointing at the card's commit, in a
/// details pane `width` wide.
fn show_card_branches(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    names: &[&str],
    width: f32,
) {
    let repo_id = gitcomet_state::model::RepoId(41);
    let target = gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_width = px(width);
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            repo.branches = Loadable::Ready(Arc::new(
                names
                    .iter()
                    .map(|name| gitcomet_core::domain::Branch {
                        name: (*name).into(),
                        target: target.clone(),
                        upstream: None,
                        divergence: None,
                        publication: Default::default(),
                        committed_at: None,
                    })
                    .collect(),
            ));
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);
}

fn toggle_card_refs(cx: &mut gpui::VisualTestContext) {
    let toggle = cx.debug_bounds("commit_card_refs_toggle").unwrap();
    simulate_counted_click(cx, toggle.center(), 1);
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn commit_card_with_many_refs_can_be_collapsed_in_a_short_pane(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    cx.simulate_resize(gpui::size(px(1260.), px(600.)));
    for (count, last) in [
        (20, "commit_card_ref_badge_local:long-name-of-branch-19"),
        (80, "commit_card_ref_badge_local:long-name-of-branch-79"),
        (
            2_000,
            "commit_card_ref_badge_local:long-name-of-branch-1999",
        ),
    ] {
        let names = (0..count)
            .map(|i| format!("long-name-of-branch-{i}"))
            .collect::<Vec<_>>();
        show_card_branches(
            cx,
            &view,
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
            340.,
        );
        toggle_card_refs(cx);
        let card = cx.debug_bounds("commit_details_card").unwrap();
        let scroll = cx.debug_bounds("commit_card_refs_scroll").unwrap();
        assert!(scroll.bottom() <= card.bottom() && card.bottom() < px(600.));
        if count >= 80 {
            assert!(
                cx.debug_bounds(last).is_none(),
                "offscreen refs shouldn't build controls"
            );
        }
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: scroll.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-100_000.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        draw_and_drain_test_window(cx);
        let toggle = cx.debug_bounds("commit_card_refs_toggle").unwrap();
        let last = cx.debug_bounds(last).unwrap();
        assert!(
            last.top() >= scroll.top() && last.bottom() <= scroll.bottom(),
            "{last:?} outside {scroll:?}"
        );
        if count >= 80 {
            assert!(
                toggle.top() >= card.top() && toggle.bottom() <= scroll.top(),
                "Show less stays above the list"
            );
        } else {
            assert!(toggle.top() >= scroll.top() && toggle.bottom() <= scroll.bottom());
        }
        toggle_card_refs(cx);
        assert!(cx.debug_bounds("commit_card_refs_scroll").is_none());
        assert!(
            cx.debug_bounds("commit_card_ref_badge_local:long-name-of-branch-4")
                .is_none()
        );
    }
}

#[gpui::test]
fn commit_card_expansion_stays_in_its_repository(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    show_card_branches(cx, &view, &["main", "one", "two", "three", "other"], 500.);
    let last = "commit_card_ref_badge_local:other";
    toggle_card_refs(cx);
    assert!(cx.debug_bounds(last).is_some());
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            let mut sibling = state.repos[0].clone();
            sibling.id = gitcomet_state::model::RepoId(42);
            sibling.spec.workdir = "/tmp/repo-other-card".into();
            state.active_repo = Some(sibling.id);
            state.repos.push(sibling);
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("commit_card_refs_toggle").is_some());
    assert!(cx.debug_bounds(last).is_none());
}

/// A branch badge's left and right edges and its top.
fn branch_badge_bounds(cx: &mut gpui::VisualTestContext, name: &str) -> (Pixels, Pixels, Pixels) {
    let badge: &'static str =
        Box::leak(format!("commit_card_ref_badge_local:{name}").into_boxed_str());
    let badge = cx.debug_bounds(badge).expect(badge);
    (badge.left(), badge.right(), badge.top())
}

#[gpui::test]
fn commit_card_moves_refs_below_merge_parents_before_shortening_their_names(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) =
        commit_card_fixture_with_parents(cx, &[CHIP_PARENT_SHA, CHIP_SECOND_PARENT_SHA]);
    let names = ["cleanup-project-workflows", "cleanup-old-project-workflows"];
    let widths = |cx: &mut gpui::VisualTestContext, width| {
        show_card_branches(cx, &view, &names, width);
        names.map(|name| {
            let (left, right, _) = branch_badge_bounds(cx, name);
            right - left
        })
    };
    let whole = widths(cx, 1000.0);
    let after_wrap = widths(cx, 605.0);
    let parent = cx.debug_bounds("commit_card_parent_2").unwrap();
    let (_, _, first) = branch_badge_bounds(cx, names[0]);
    let (_, _, second) = branch_badge_bounds(cx, names[1]);
    assert!(
        first >= parent.bottom() && first == second,
        "both refs fit together below the parents"
    );
    for (width, full) in after_wrap.into_iter().zip(whole) {
        assert!(
            (width - full).abs() < px(1.0),
            "the whole name fits on the next line"
        );
    }
}

#[gpui::test]
fn commit_card_keeps_the_toggle_with_refs_that_fit_together_on_a_fresh_line(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let names = ["main", "one", "two", "fix", "dev"];
    for (expanded, widths) in [(false, 500..=650), (true, 620..=810)] {
        let mut beside_parent = false;
        let mut below_parent = false;
        for width in widths.step_by(12) {
            show_card_branches(cx, &view, &names, width as f32);
            let parent = cx.debug_bounds("commit_card_parent").unwrap();
            let first = branch_badge_bounds(cx, "main").2;
            let toggle = cx.debug_bounds("commit_card_refs_toggle").unwrap();
            assert!(
                (first - toggle.top()).abs() < px(1.0),
                "toggle left alone at {width}px, expanded={expanded}"
            );
            beside_parent |= first < parent.bottom();
            below_parent |= first >= parent.bottom();
        }
        assert!(
            beside_parent && below_parent,
            "cover both layouts, expanded={expanded}"
        );
        if !expanded {
            let toggle = cx.debug_bounds("commit_card_refs_toggle").unwrap();
            simulate_counted_click(cx, toggle.center(), 1);
            draw_and_drain_test_window(cx);
            assert!(cx.debug_bounds("commit_card_ref_badge_local:dev").is_some());
        }
    }
}

/// Long names pack as many badges onto a line as fit at the narrowest
/// badge width, then grow until the line is full, rather than taking a
/// line each.
#[gpui::test]
fn commit_card_branch_badges_pack_onto_lines_and_grow_into_the_rest(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let branches = [
        "claude/gitcomet-child-processes-364bce",
        "claude/charming-lumiere-4dada4-with-a-long-tail",
        "feature/super-long-branch-name-that-needs-truncation",
        "release/2026-11/the-next-big-milestone-candidate",
    ];

    for width in [420.0, 280.0] {
        show_card_branches(cx, &view, &branches, width);
        let card = cx
            .debug_bounds("commit_details_card")
            .expect("expected the commit card");
        let mut badges: Vec<_> = branches
            .iter()
            .map(|name| branch_badge_bounds(cx, name))
            .collect();
        badges.sort_by(|a, b| a.2.partial_cmp(&b.2).expect("finite"));
        let lines: Vec<_> = badges
            .chunk_by(|a, b| (a.2 - b.2).abs() < px(1.0))
            .collect();
        assert!(
            lines.len() <= 2,
            "{width}px pane: four long badges pack two to a line, badges {badges:?}"
        );

        // The parent SHA starts the first line, so a wrapped line's first
        // badge marks the card's inset, the same on both sides.
        let inset = lines.last().expect("a line")[0].0 - card.left();
        let row_right = card.right() - inset;
        for line in &lines {
            let right = line.iter().map(|badge| badge.1).fold(px(0.0), Pixels::max);
            assert!(
                (right - row_right).abs() < px(1.5),
                "{width}px pane: a line of long badges fills the row to {row_right:?}, \
                 line {line:?}"
            );
        }
    }
}

/// A short name keeps its own width while the long ones beside it grow.
#[gpui::test]
fn commit_card_short_branch_badge_does_not_stretch(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let long = "feature/super-long-branch-name-that-needs-truncation";
    let branches = ["main", long];
    let widths = |cx: &mut gpui::VisualTestContext, width: f32| {
        show_card_branches(cx, &view, &branches, width);
        let width_of = |cx: &mut gpui::VisualTestContext, name| {
            let (left, right, _) = branch_badge_bounds(cx, name);
            right - left
        };
        (width_of(cx, "main"), width_of(cx, long))
    };

    let (short_narrow, long_narrow) = widths(cx, 420.0);
    let (short_wide, long_wide) = widths(cx, 700.0);
    assert!(
        (short_narrow - short_wide).abs() < px(0.5),
        "the short badge keeps its width, {short_narrow:?} then {short_wide:?}"
    );
    assert!(
        long_wide > long_narrow,
        "the long badge takes the extra room, {long_narrow:?} then {long_wide:?}"
    );
}

/// A badge whose whole name fits the line shows all of it.
#[gpui::test]
fn commit_card_branch_badge_shows_its_whole_name_when_the_line_has_room(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let name = "feature/ref-badges-grow";
    show_card_branches(cx, &view, &[name], 420.0);

    let label: &'static str = Box::leak(format!("commit_card_ref_local:{name}").into_boxed_str());
    let bounds = cx.debug_bounds(label).expect(label);
    cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        None,
        "the whole name is on screen, so there is nothing to tooltip"
    );
}

/// Lists the chip fixture's commit in the stash list at `index`, after
/// `index` other stashes.
fn list_chip_commit_as_stash(
    view: &gpui::Entity<crate::view::GitCometView>,
    cx: &mut gpui::VisualTestContext,
    index: usize,
) {
    let repo_id = gitcomet_state::model::RepoId(41);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .expect("fixture repo");
            let mut stashes: Vec<_> = (0..index)
                .map(|ix| gitcomet_core::domain::StashEntry {
                    index: ix,
                    id: gitcomet_core::domain::CommitId(format!("{ix:0>40}").into()),
                    message: "On main: newer".into(),
                    created_at: None,
                })
                .collect();
            stashes.push(gitcomet_core::domain::StashEntry {
                index,
                id: gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into()),
                message: "On main: saved".into(),
                created_at: None,
            });
            repo.stashes = Loadable::Ready(Arc::new(stashes));
            repo.stashes_rev = repo.stashes_rev.wrapping_add(1);
            push_test_state(this, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);
}

fn close_details_tooltip(
    view: &gpui::Entity<crate::view::GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<SharedString> {
    let close = cx
        .debug_bounds("commit_details_close")
        .expect("expected the close button")
        .center();
    cx.simulate_mouse_move(close, None, gpui::Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    let text = crate::view::test_support::tooltip_text(cx, view);
    cx.simulate_mouse_move(
        gpui::point(px(1.0), px(1.0)),
        None,
        gpui::Modifiers::default(),
    );
    text
}

#[gpui::test]
fn the_commit_card_distinguishes_stashes_that_share_a_commit(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    let entries: Vec<_> = ["On main: new", "On main: old"]
        .into_iter()
        .enumerate()
        .map(|(index, message)| gitcomet_core::domain::StashEntry {
            index,
            id: gitcomet_core::domain::CommitId(CHIP_COMMIT_SHA.into()),
            message: message.into(),
            created_at: None,
        })
        .collect();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let mut state = (*view.state).clone();
            let repo = state
                .repos
                .iter_mut()
                .find(|repo| repo.id == repo_id)
                .unwrap();
            repo.stashes = Loadable::Ready(Arc::new(entries.clone()));
            repo.stashes_rev += 1;
            push_test_state(view, Arc::new(state), cx);
        });
    });
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("commit_card_stash_menu_0").is_some());
    let older = cx
        .debug_bounds("commit_card_stash_menu_1")
        .expect("older stash menu");
    simulate_counted_click(cx, older.center(), 1);
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.update(|_, app| crate::view::test_support::popover_kind(view.read(app), app)),
        Some(PopoverKind::StashMenu {
            repo_id,
            stash: cx.update(|_, app| view
                .read(app)
                .state
                .repos
                .iter()
                .find(|r| r.id == repo_id)
                .unwrap()
                .stash_targets()
                .nth(1)
                .unwrap())
        })
    );
}

/// A selected stash is titled as one and carries a Stash pill whose menu
/// follows the stash as the list renumbers. A plain commit gets neither.
#[gpui::test]
fn a_selected_stash_reads_stash_details_with_its_pill(cx: &mut gpui::TestAppContext) {
    let (view, cx) = commit_card_chip_fixture(cx);
    let repo_id = gitcomet_state::model::RepoId(41);
    assert_eq!(
        close_details_tooltip(&view, cx),
        Some("Close commit details".into())
    );
    assert!(cx.debug_bounds("commit_card_ref_badge_stash:1").is_none());
    assert!(cx.debug_bounds("commit_card_stash_menu_0").is_none());

    list_chip_commit_as_stash(&view, cx, 1);
    assert_eq!(
        close_details_tooltip(&view, cx),
        Some("Close stash details".into())
    );
    assert!(cx.debug_bounds("commit_card_ref_badge_stash:1").is_some());

    let chevron = cx
        .debug_bounds("commit_card_stash_menu_1")
        .expect("expected the stash pill's chevron");
    simulate_counted_click(cx, chevron.center(), 1);
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app)),
        Some(PopoverKind::StashMenu {
            repo_id,
            stash: cx.update(|_, app| view
                .read(app)
                .state
                .repos
                .iter()
                .find(|r| r.id == repo_id)
                .unwrap()
                .resolve_stash(&crate::view::test_support::stash_target(
                    1,
                    CHIP_COMMIT_SHA,
                    "On main: saved",
                    None
                ))
                .unwrap()),
        })
    );
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });

    // Popping the newer stash renumbers this one.
    list_chip_commit_as_stash(&view, cx, 0);
    assert!(cx.debug_bounds("commit_card_stash_menu_0").is_some());
    assert!(cx.debug_bounds("commit_card_stash_menu_1").is_none());
}
