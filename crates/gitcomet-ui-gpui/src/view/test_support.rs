use super::*;
use gitcomet_ui_terminal::{TerminalBackendEvent, TerminalViewportView};
use std::time::Duration;

pub(in crate::view) fn terminal_instance(
    session_seq: u64,
    events_rx: Option<smol::channel::Receiver<TerminalBackendEvent>>,
    cx: &mut gpui::Context<GitCometView>,
) -> TerminalInstance {
    let focus_handle = cx.focus_handle().tab_index(0).tab_stop(false);
    let viewport =
        cx.new(|cx| TerminalViewportView::with_backend(focus_handle.clone(), None, None, cx));
    TerminalInstance {
        focus_handle,
        pty_sender: None,
        child_pid: None,
        events_rx,
        connected: true,
        viewport,
        session_seq,
        title: format!("terminal-{session_seq}"),
        pending_input: None,
    }
}

impl GitCometView {
    /// Opens a window and lets its store finish the startup work, so that a
    /// test can close it: see [`drain_store_worker`].
    pub(crate) fn open_test_window(
        cx: &mut gpui::TestAppContext,
        store: AppStore,
        events: smol::channel::Receiver<StoreEvent>,
    ) -> (Entity<Self>, &mut gpui::VisualTestContext) {
        let (view, cx) =
            cx.add_window_view(|window, cx| Self::new(store, events, None, window, cx));
        drain_store_worker(&view, cx);
        (view, cx)
    }
}

pub(in crate::view) fn stash_target(
    index: usize,
    id: &str,
    message: &str,
    created_at: Option<std::time::SystemTime>,
) -> StashTarget {
    let entry = gitcomet_core::domain::StashEntry {
        index,
        id: CommitId(id.into()),
        message: message.into(),
        created_at,
    };
    StashTarget::at(&[entry], index).unwrap()
}

pub(in crate::view) fn diff_renderer(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> Entity<DiffRenderer> {
    cx.update(|_, app| view.read(app).diff_renderer.clone())
}

pub(in crate::view) fn marker_tick_centers(
    cx: &mut gpui::VisualTestContext,
    id: &'static str,
) -> Vec<gpui::Point<gpui::Pixels>> {
    let bar = cx.debug_bounds(id).unwrap();
    cx.update(|window, app| {
        let _ = window.draw(app);
        let scale = window.scale_factor();
        let mut points = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let x = quad.bounds.left().0 / scale;
                x >= f32::from(bar.left())
                    && x < f32::from(bar.left()) + crate::kit::MINIMAP_COLUMN_WIDTH_PX
                    && ((quad.bounds.size.width.0 == 6. * scale
                        && quad.bounds.size.height.0 == 2. * scale)
                        || (quad.bounds.size.width.0 == 14. * scale
                            && quad.bounds.size.height.0 == 3. * scale))
            })
            .map(|quad| {
                gpui::point(
                    bar.left() + gpui::px(10.),
                    gpui::px((quad.bounds.top().0 + quad.bounds.size.height.0 * 0.5) / scale),
                )
            })
            .collect::<Vec<_>>();
        points.sort_by(|a, b| f32::from(a.y).total_cmp(&f32::from(b.y)));
        points.dedup();
        points
    })
}

/// Hides `remotes` from the history graph, as the repository's shared
/// preferences would after the menu toggle.
pub(crate) fn hide_remotes_in_history(repo: &mut RepoState, remotes: &[&str]) {
    repo.shared_preferences = Some(gitcomet_state::model::RepositoryPreferencesSnapshot {
        key: gitcomet_state::model::RepositoryKey::Worktree(repo.spec.workdir.clone()),
        revision: 1,
        preferences: Arc::new(gitcomet_state::model::SharedRepositoryPreferences {
            history_mode: repo.history_state.history_scope,
            history_hidden_remotes: remotes.iter().map(|remote| remote.to_string()).collect(),
            ..Default::default()
        }),
    });
}

pub(crate) fn install_working_tree_repositories(store: &AppStore) {
    for repo in &store.snapshot().repos {
        if !repo.has_working_tree() {
            continue;
        }
        let backend = store
            .repository(repo.id, repo.lifetime())
            .unwrap_or_else(|| {
                Arc::new(gitcomet_core::test_support::UnconfiguredRepository::new(
                    &repo.spec.workdir,
                ))
            });
        store.insert_repo_for_test(repo.id, backend);
    }
}

#[test]
fn fixture_repository_survives_refresh_after_its_lifetime_changes() {
    let (store, _events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    let directory = tempfile::tempdir().unwrap();
    let repo_id = RepoId(1);
    let fixture = || {
        let mut repo = RepoState::new_opening(
            repo_id,
            gitcomet_core::domain::RepoSpec {
                workdir: directory.path().to_path_buf(),
            },
        );
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        repo.open = Loadable::Ready(());
        Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            ..AppState::test_default()
        })
    };
    let initial = fixture();
    store.replace_snapshot_for_test(initial.clone());
    let backend: Arc<dyn gitcomet_core::services::GitRepository> = Arc::new(
        gitcomet_core::test_support::UnconfiguredRepository::new(directory.path()),
    );
    store.insert_repo_for_test(repo_id, Arc::clone(&backend));
    assert!(Arc::ptr_eq(
        &store
            .repository(repo_id, initial.repos[0].lifetime())
            .unwrap(),
        &backend,
    ));

    let replacement = fixture();
    let lifetime = replacement.repos[0].lifetime();
    assert_ne!(lifetime, initial.repos[0].lifetime());
    store.replace_snapshot_for_test(replacement);
    install_working_tree_repositories(&store);
    store.dispatch(Msg::LoadFileBrowser {
        repo_id,
        source: gitcomet_core::domain::FileSource::WorkingDirectory,
    });
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    let retained = store
        .repository(repo_id, lifetime)
        .expect("fixture backend remains open");
    assert!(Arc::ptr_eq(&retained, &backend));
}

/// Whether a quit or restart is waiting on its close guards.
pub(in crate::view) fn quit_is_pending(cx: &mut gpui::VisualTestContext) -> bool {
    cx.cx.update(|app| {
        app.try_read_global::<crate::app::PendingRestart>()
            .is_some_and(crate::app::PendingRestart::is_pending)
    })
}

pub(crate) fn push_test_state(
    view: &GitCometView,
    state: Arc<AppState>,
    cx: &mut impl gpui::AppContext,
) {
    view.ui_model.update(cx, |model, cx| {
        model.set_state(state, cx);
    });
}

pub(crate) fn sync_store_snapshot(view: &GitCometView, cx: &mut impl gpui::AppContext) {
    push_test_state(view, view.store.snapshot(), cx);
}

pub(crate) fn startup_repository_state_for_test(
    view: &GitCometView,
) -> (bool, usize, Option<std::path::PathBuf>) {
    (
        view.startup_repo_bootstrap_pending,
        view.state.repos.len(),
        view.active_repo_workdir(),
    )
}

pub(crate) fn dispatch_restore_session_for_test(
    view: &GitCometView,
    open_repos: Vec<std::path::PathBuf>,
    active_repo: Option<std::path::PathBuf>,
) {
    view.store.dispatch(Msg::RestoreSession {
        open_repos,
        active_repo,
    });
}

pub(crate) fn activate_closed_repo_picker_entry_for_test(
    view: &GitCometView,
    path: std::path::PathBuf,
    cx: &mut gpui::Context<GitCometView>,
) {
    view.popover_host.update(cx, |host, cx| {
        host.activate_closed_repo_picker_entry_for_test(path, cx);
    });
}

/// Close every error toast, for fixtures whose backend reports errors the
/// test is not about: error toasts stay, and would cover the controls it clicks.
pub(crate) fn dismiss_error_toasts(view: &Entity<GitCometView>, cx: &mut App) {
    let toast_host = view.read(cx).toast_host.clone();
    toast_host.update(cx, |host, cx| host.dismiss_all_errors(cx));
}

pub(crate) fn apply_state_snapshot_for_test(
    view: &mut GitCometView,
    state: Arc<AppState>,
    cx: &mut gpui::Context<GitCometView>,
) {
    view.apply_state_snapshot(state, cx);
}

pub(crate) fn set_sidebar_width_for_test(
    view: &mut GitCometView,
    width: gpui::Pixels,
    cx: &mut gpui::Context<GitCometView>,
) {
    view.set_sidebar_width_from_pixels(width);
    view.sidebar_render_width = width;
    view.sidebar_width_anim_seq = view.sidebar_width_anim_seq.wrapping_add(1);
    view.sidebar_width_animating = false;
    cx.notify();
}

pub(crate) fn popover_is_open(view: &GitCometView, app: &App) -> bool {
    popover_kind(view, app).is_some()
}

pub(crate) fn command_palette_is_open(view: &GitCometView) -> bool {
    view.command_palette_open
}

/// The Reveal Commit dialog reports two things: the root's flag, and the
/// dialog's own. They only disagree if a close path forgot one of them.
pub(crate) fn reveal_commit_is_open(view: &GitCometView, app: &App) -> bool {
    let dialog_open = view.reveal_commit_dialog.read(app).is_open();
    assert_eq!(
        view.reveal_commit_open, dialog_open,
        "the root flag and the dialog disagree about being open"
    );
    dialog_open
}

/// `(scrolled, max_scroll)` of the repository tab strip, in pixels.
pub(crate) fn repo_tab_scroll(view: &GitCometView, app: &App) -> (Pixels, Pixels) {
    view.repo_tabs_bar.read(app).tab_scroll_for_tests()
}

/// Window-space bounds of the scrollable repository tab strip.
pub(crate) fn repo_tab_strip_viewport(view: &GitCometView, app: &App) -> gpui::Bounds<Pixels> {
    view.repo_tabs_bar.read(app).tab_strip_viewport_for_tests()
}

pub(crate) fn pressed_repo_tab(view: &GitCometView, app: &App) -> Option<RepoId> {
    view.repo_tabs_bar.read(app).pressed_repo_tab_for_tests()
}

pub(crate) fn repo_external_folder_drag_active(view: &GitCometView, app: &App) -> bool {
    view.repo_tabs_bar
        .read(app)
        .external_folder_drag_active_for_tests()
}

pub(crate) fn repo_external_folder_drag_hovered(view: &GitCometView, app: &App) -> bool {
    view.repo_tabs_bar
        .read(app)
        .external_folder_drag_hovered_for_tests()
}

pub(crate) fn external_drag_classification_seq(view: &GitCometView) -> u64 {
    view.external_drag_classification_seq
}

pub(crate) fn add_repo_menu_is_open(view: &GitCometView, app: &App) -> bool {
    matches!(popover_kind(view, app), Some(PopoverKind::AddRepoMenu))
}

pub(crate) fn app_menu_focus_handle(view: &GitCometView, app: &App) -> FocusHandle {
    view.title_bar.read(app).app_menu_focus_handle_for_test()
}

pub(crate) fn titlebar_drag_is_armed(view: &GitCometView, app: &App) -> bool {
    view.title_bar.read(app).title_drag_armed_for_test()
}

pub(in crate::view) fn history_refs_hover_is_open(view: &GitCometView, app: &App) -> bool {
    view.history_refs_hover_host.read(app).is_open_for_tests()
}

pub(in crate::view) fn history_refs_hover_source_bounds(
    view: &GitCometView,
    app: &App,
) -> Option<Bounds<Pixels>> {
    view.history_refs_hover_host
        .read(app)
        .source_bounds_for_tests()
}

pub(in crate::view) fn history_refs_hover_pinned_item_ix(
    view: &GitCometView,
    app: &App,
) -> Option<usize> {
    view.history_refs_hover_host
        .read(app)
        .pinned_item_ix_for_tests()
}

pub(in crate::view) fn history_refs_hover_pinned_item_text(
    view: &GitCometView,
    app: &App,
) -> Option<SharedString> {
    view.history_refs_hover_host
        .read(app)
        .pinned_item_text_for_tests()
}

pub(in crate::view) fn popover_kind(view: &GitCometView, app: &App) -> Option<PopoverKind> {
    view.popover_host.read(app).popover_kind_for_tests()
}

pub(in crate::view) fn right_click_menu(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    selector: &'static str,
) -> Option<PopoverKind> {
    let at = cx.debug_bounds(selector).expect(selector).center();
    let modifiers = gpui::Modifiers::default();
    cx.simulate_mouse_move(at, None, modifiers);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, modifiers);
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, modifiers);
    cx.simulate_mouse_move(point(px(2.0), px(2.0)), None, modifiers);
    cx.run_until_parked();
    redraw(cx);
    cx.update(|_, app| popover_kind(view.read(app), app))
}

pub(in crate::view) fn assert_active_badge(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
) {
    let open = cx.update(|_, app| lane_colors::ChipColors::menu_open(AppTheme::current(app)));
    let quads = crate::test_support::painted_control_quads(cx, selector);
    assert!(
        quads.iter().any(|(fill, _)| *fill == open.bg.into()),
        "{selector} fill"
    );
    assert!(
        quads
            .iter()
            .any(|(_, border)| *border == open.border.into()),
        "{selector} outline"
    );
}

pub(crate) fn click_with(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
    modifiers: gpui::Modifiers,
) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should render"))
        .center();
    cx.simulate_mouse_move(center, None, modifiers);
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, modifiers);
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, modifiers);
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

pub(crate) fn ctrl() -> gpui::Modifiers {
    gpui::Modifiers {
        control: true,
        ..Default::default()
    }
}

pub(crate) fn shift() -> gpui::Modifiers {
    gpui::Modifiers {
        shift: true,
        ..Default::default()
    }
}

/// Deliver the store's current state to the UI model and draw the frame it produces.
/// Callers that just dispatched a message must first wait for the worker.
pub(crate) fn redraw_from_store(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| view.update(app, |view, cx| sync_store_snapshot(view, cx)));
    redraw(cx);
}

pub(crate) fn redraw(cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

pub(crate) fn scheduled_frames_show(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> bool {
    let handle = cx.update(|window, _| window.window_handle());
    let platform = cx.cx.test_window(handle);
    for _ in 0..8 {
        if cx.debug_bounds(selector).is_some() {
            return true;
        }
        if !platform.simulate_scheduled_frame() {
            break;
        }
        cx.run_until_parked();
    }
    cx.debug_bounds(selector).is_some()
}

/// Blocks until the store worker has reduced every message dispatched so far,
/// and those it sent itself while handling their effects, such as the failure
/// of an action whose repository has no backend.
///
/// GPUI's test executor does not drive the worker thread, so a snapshot read
/// right after a dispatch may predate it. A plain message sent now is reduced
/// strictly after everything already queued (only control messages overtake,
/// and only internal ones), so its acknowledgment covers every earlier
/// dispatch without changing preferences. The worker's own messages were
/// queued by then, so a second one covers them.
/// What a task on another thread sends can still land later; wait on its own
/// state when a test depends on it.
///
/// Call this before a test closes a window, deletes its workspace or quits.
/// The app puts that off while the store is busy, and tries again on GPUI's
/// clock, which stands still in tests.
pub(crate) fn drain_store_worker(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    let store = cx.update(|_window, app| view.read(app).store.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    for _ in 0..2 {
        cx.run_until_parked();
        let barrier = store.barrier_for_test();
        loop {
            match barrier.recv_timeout(Duration::from_millis(10)) {
                Ok(_) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("store worker stopped before its barrier")
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the store worker did not acknowledge its barrier"
            );
            cx.run_until_parked();
        }
    }
}

/// The repo's `ops_rev`, bumped when a local action begins and again when it
/// finishes. Read after [`drain_store_worker`], it has moved since an earlier
/// read if and only if an action was dispatched in between. The in-flight
/// counters cannot say that: against a backend that never opens a repository
/// an action completes at once with a missing-handle error, so they are back
/// to zero on both sides of the worker.
pub(crate) fn repo_ops_rev(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: gitcomet_state::model::RepoId,
) -> u64 {
    cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| repo.ops_rev)
            .expect("the repo under test is in the store")
    })
}

/// Inspect render output inside a frame so GPUI releases arena-owned elements.
/// Return only inspected data; rendered elements must stay inside the callback.
pub(crate) fn inspect_render<R>(
    cx: &mut gpui::VisualTestContext,
    inspect: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    let mut result = None;
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(
            gpui::AvailableSpace::MinContent,
            gpui::AvailableSpace::MinContent,
        ),
        |window, app| {
            result = Some(inspect(window, app));
            gpui::Empty
        },
    );
    result.expect("render inspection should run while drawing the test frame")
}

/// Publishes `state` to the window as the store would, and draws it.
pub(crate) fn publish_state(
    view: &gpui::Entity<GitCometView>,
    state: AppState,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|_window, app| {
        view.update(app, |view, cx| push_test_state(view, Arc::new(state), cx));
    });
    cx.run_until_parked();
    redraw(cx);
}

pub(crate) fn wait_for_native_tooltip(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    redraw(cx);
}

pub(crate) fn tooltip_text(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> Option<SharedString> {
    redraw(cx);
    cx.update(|_window, app| view.read(app).tooltip_text_for_test(app))
}

pub(crate) fn open_repo_panel_visible(view: &GitCometView) -> bool {
    view.open_repo_panel
}

pub(crate) fn show_timezone(view: &GitCometView) -> bool {
    view.show_timezone
}

pub(in crate::view) fn change_tracking_view(view: &GitCometView) -> ChangeTrackingView {
    view.change_tracking_view
}

pub(in crate::view) fn diff_scroll_sync(view: &GitCometView) -> DiffScrollSync {
    view.diff_scroll_sync
}

pub(in crate::view) fn diff_content_mode(view: &GitCometView) -> DiffContentMode {
    view.diff_content_mode
}

pub(in crate::view) fn diff_whitespace_mode(view: &GitCometView) -> DiffWhitespaceMode {
    view.diff_whitespace_mode
}

pub(in crate::view) fn diff_case_mode(view: &GitCometView, cx: &gpui::App) -> DiffCaseMode {
    view.ui_model.read(cx).preferences.diff.case_mode
}

pub(in crate::view) fn diff_reveal_whitespace_chars(view: &GitCometView) -> bool {
    view.diff_reveal_whitespace_chars
}

pub(in crate::view) fn diff_word_wrap(view: &GitCometView) -> bool {
    view.diff_word_wrap
}

pub(in crate::view) fn diff_lens(view: &GitCometView, cx: &gpui::App) -> bool {
    view.ui_model.read(cx).preferences.diff.lens
}

pub(in crate::view) fn diff_show_line_numbers(view: &GitCometView) -> bool {
    view.diff_show_line_numbers
}

fn diff_pane_theme(view: &GitCometView, app: &App) -> AppTheme {
    view.diff_renderer.read(app).theme
}

/// `view`, its window and its diff pane colour diffs with `palette`, as the
/// view's theme defines it.
pub(in crate::view) fn assert_diff_palette(
    view: &GitCometView,
    app: &App,
    palette: crate::appearance::DiffPalette,
) {
    let metrics = crate::appearance::current(app);
    assert_eq!(metrics.diff_palette, palette);
    let colors = |diff_palette| {
        let metrics = crate::appearance::Appearance {
            diff_palette,
            ..metrics
        };
        view.theme.with_appearance(metrics).colors.diff
    };
    let window_theme = AppTheme::for_window(app, view.window_handle.window_id()).unwrap();
    for (owner, theme) in [
        ("view", view.theme),
        ("window", window_theme),
        ("diff pane", diff_pane_theme(view, app)),
    ] {
        assert_eq!(theme.metrics.diff_palette, palette, "{owner}");
        assert_eq!(theme.colors.diff, colors(palette), "{owner}");
    }
    for other in crate::appearance::DiffPalette::ALL {
        assert_eq!(colors(other) == colors(palette), other == palette);
    }
}

pub(in crate::view) fn assert_italic_comments(view: &GitCometView, app: &App, enabled: bool) {
    assert_eq!(crate::appearance::current(app).italic_comments, enabled);
    assert_eq!(view.theme.metrics.italic_comments, enabled);
    let theme = diff_pane_theme(view, app);
    assert_eq!(theme.metrics.italic_comments, enabled);
    let expected = if enabled {
        gpui::FontStyle::Italic
    } else {
        gpui::FontStyle::Normal
    };
    let style = crate::kit::syntax_style::syntax_highlight_style(
        theme,
        gitcomet_text::SyntaxTokenKind::Comment,
    )
    .expect("highlight for the comment");
    assert_eq!(style.font_style, Some(expected));
    assert_eq!(style.font_weight, Some(gpui::FontWeight::NORMAL));
}

fn click_menu_over_copy_notice(
    cx: &mut gpui::VisualTestContext,
    selector: impl FnOnce(&mut gpui::VisualTestContext) -> &'static str,
    open: impl FnOnce(gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App),
) -> &'static str {
    cx.update(|window, app| {
        crate::clipboard::copy_text(
            window.window_handle().window_id(),
            "previous".into(),
            crate::clipboard::CopySource::FileName,
            "File name",
            app,
        );
    });
    redraw(cx);
    let close = cx.debug_bounds("toast_close_1").unwrap().center();
    let anchor = gpui::point(close.x - px(142.0), close.y + px(26.0));
    cx.update(|window, app| open(anchor, window, app));
    cx.run_until_parked();
    redraw(cx);
    let selector = selector(cx);
    let action = cx.debug_bounds(selector).unwrap();
    assert!(
        action.contains(&close),
        "{action:?} should overlap {close:?}"
    );
    cx.simulate_click(close, gpui::Modifiers::default());
    cx.run_until_parked();
    selector
}

pub(in crate::view) fn path_menu_edit_enabled(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    path: &'static str,
) -> bool {
    click_with(cx, path, gpui::Modifiers::default());
    cx.run_until_parked();
    let enabled = cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            let enabled = host.menu_edit_enabled(cx);
            host.close_popover(cx);
            enabled
        })
    });
    redraw(cx);
    enabled
}

pub(in crate::view) fn assert_diff_menu_over_copy_notice(
    cx: &mut gpui::VisualTestContext,
    diff: &Entity<DiffRenderer>,
    selector: impl FnOnce(&mut gpui::VisualTestContext) -> &'static str,
) {
    let selector = click_menu_over_copy_notice(cx, selector, |anchor, window, app| {
        diff.update(app, |pane, cx| {
            pane.open_popover_at(PopoverKind::DiffMenu, anchor, window, cx);
        });
    });
    redraw(cx);
    assert!(cx.debug_bounds("toast_close_1").is_some());
    assert!(cx.debug_bounds(selector).is_none());
}

pub(in crate::view) fn assert_hosted_menu_over_copy_notice(
    cx: &mut gpui::VisualTestContext,
    host: gitcomet_extension_api::WindowHost,
    selector: &'static str,
) {
    use gitcomet_extension_api::{HostedAction, HostedMenuItem};
    click_menu_over_copy_notice(
        cx,
        |_| selector,
        |anchor, _, app| {
            let id = host.id();
            let action = HostedAction::new("Copy path", move |app| {
                crate::clipboard::copy_text(
                    id,
                    "next".into(),
                    crate::clipboard::CopySource::Extension,
                    "Path",
                    app,
                );
            });
            host.open_menu(anchor, vec![HostedMenuItem::action(action)], app)
                .unwrap();
        },
    );
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("next")
    );
}

/// No-op backend shared by view tests: `open` always fails as unsupported.
pub(crate) struct TestBackend;

impl gitcomet_core::services::GitBackend for TestBackend {
    fn open(
        &self,
        _workdir: &std::path::Path,
    ) -> gitcomet_core::services::Result<Arc<dyn gitcomet_core::services::GitRepository>> {
        Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::Unsupported("Test backend does not open repositories"),
        ))
    }
}

// Standalone fixtures stay outside repository routing when an ancestor
// of the temporary directory contains a .git entry.
pub(crate) struct StandaloneBackend;

impl gitcomet_core::services::GitBackend for StandaloneBackend {
    fn open(
        &self,
        _workdir: &std::path::Path,
    ) -> gitcomet_core::services::Result<Arc<dyn gitcomet_core::services::GitRepository>> {
        Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::NotARepository,
        ))
    }
}

/// No-op backend for tests that do not touch repositories at all.
pub(crate) struct NoopBackend;

impl gitcomet_core::services::GitBackend for NoopBackend {
    fn open(
        &self,
        _workdir: &std::path::Path,
    ) -> gitcomet_core::services::Result<Arc<dyn gitcomet_core::services::GitRepository>> {
        Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::Unsupported("no repositories in this test"),
        ))
    }
}

/// Head of a real `tests/unit/helpers.ts` whose file preview once showed
/// garbled colours from row 14 on: a stale parse, not the grammar.
pub(crate) const TS_COMPILER_OPTIONS_HELPERS: &str = r#"import * as assert from 'node:assert/strict'
import * as ts from 'typescript'
import transformer from '../../src'

/*
 * Assertion based test helpers. The reference suite (tests/index.ts) compiles whole files and compares them
 * to tests/references*, these helpers compile small TSX snippets in memory so a test can pin one behaviour.
 */

// Same flavour of options as tests/index.ts: no "use strict" prologue, LF newlines
const baseCompilerOptions: ts.CompilerOptions = {
    jsx: ts.JsxEmit.Preserve,
    strict: false,
    // alwaysStrict=false is deprecated in TypeScript 6 and reported as a diagnostic without this
    ignoreDeprecations: '6.0',
    alwaysStrict: false,
    experimentalDecorators: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    newLine: ts.NewLineKind.LineFeed
}

// Compiler options that can be passed as `compilerOptions` to the transform functions
export const es5: ts.CompilerOptions = {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.ESNext}
export const es5CommonJS: ts.CompilerOptions = {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.CommonJS}
export const es2015: ts.CompilerOptions = {target: ts.ScriptTarget.ES2015, module: ts.ModuleKind.ES2015}
export const commonJS: ts.CompilerOptions = {module: ts.ModuleKind.CommonJS}

export interface TranspileResult {
    code: string
    map: string | undefined
    diagnostics: readonly ts.Diagnostic[]
}

/*
 * Compiles `input` with the plugin as an `after` transformer and returns the emitted code untouched,
 * the source map when compilerOptions.sourceMap is set, and the syntactic diagnostics of the input.
 */"#;

/// The app a capture test draws in: the platform's own text system, the
/// app's assets and a headless GPU renderer, which only Linux tests have.
#[cfg(target_os = "linux")]
pub(crate) fn capture_context() -> gpui::HeadlessAppContext {
    gpui::HeadlessAppContext::with_platform(
        gpui_platform::current_platform(true).text_system(),
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    )
}
