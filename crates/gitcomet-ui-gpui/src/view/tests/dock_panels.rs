//! The window's docks: panes that survive a frame they are not drawn in,
//! popped-out panels coming back, the branch list's data requests across
//! panes, and the layout menu behind a section header's own menu.

use super::*;
use crate::view::dock::{
    DockCommand, DockHalf, DockMenuEntry, DockMenuTarget, DockSide, PanelId, SectionId, panel_ids,
    section_ids,
};
use crate::view::panels::ContextMenuAction;

fn open_repo_window(
    cx: &mut gpui::TestAppContext,
) -> (
    AppStore,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let mut state = view_state_with_active_ready_repo(RepoId(1));
    state.git_runtime = available_git_runtime_state();
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    test_support::redraw(cx);
    (store, view, cx)
}

fn run(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, command: DockCommand) {
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.run_dock_command(command, Some(window), cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn panel(id: &str) -> PanelId {
    PanelId::from(id)
}

fn dock_pane_ids(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<gpui::EntityId> {
    cx.update(|_window, app| {
        view.read(app)
            .dock_hosts
            .sidebar_panes()
            .map(|pane| pane.entity_id())
            .collect()
    })
}

/// Ctrl+W removes a window without asking whether it may close, so the
/// panel has to come back when the window's view goes, not on the OS close.
#[gpui::test]
fn a_popped_out_panel_comes_back_when_its_window_is_removed(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = open_repo_window(cx);
    let branches = panel(panel_ids::BRANCHES);
    let windows = |cx: &mut gpui::VisualTestContext| cx.cx.update(|app| app.windows());
    let popped_out = |view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .is_dock_panel_popped_out(&PanelId::from(panel_ids::BRANCHES))
        })
    };
    assert!(cx.debug_bounds("sidebar_tab_branches").is_some());
    let before = windows(cx);

    run(&view, cx, DockCommand::PopOut(branches.clone()));
    let after = windows(cx);
    assert_eq!(after.len(), before.len() + 1);
    let popped = *after
        .iter()
        .find(|window| !before.contains(window))
        .unwrap();
    assert!(popped_out(&view, cx));
    assert!(
        cx.debug_bounds("sidebar_tab_branches").is_none(),
        "Branches left the main window"
    );

    cx.cx.update(|app| {
        popped
            .update(app, |_, window, _| window.remove_window())
            .unwrap()
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(windows(cx).len(), before.len());
    assert!(!popped_out(&view, cx), "the panel is docked again");
    assert!(
        cx.debug_bounds("sidebar_tab_branches").is_some(),
        "Branches draws in the main window again"
    );

    // And it can go out again.
    run(&view, cx, DockCommand::PopOut(branches));
    assert_eq!(windows(cx).len(), before.len() + 1);
    assert!(popped_out(&view, cx));
}

/// A panel that holds sections of both kinds shows both in a window of its
/// own, as in its dock, and follows the layout while it is there.
#[gpui::test]
fn a_popped_out_panel_draws_the_sections_moved_into_it(cx: &mut gpui::TestAppContext) {
    // Whether the window draws a branch list and the staged files.
    fn drawn(window: &mut gpui::VisualTestContext) -> [bool; 2] {
        window.run_until_parked();
        test_support::redraw(window);
        ["sidebar_branches_body", "staged_header"].map(|name| window.debug_bounds(name).is_some())
    }
    for (host, section, home, without) in [
        (
            panel_ids::CHANGES,
            section_ids::TAGS,
            panel_ids::BRANCHES,
            [false, true],
        ),
        (
            panel_ids::BRANCHES,
            section_ids::STAGED,
            panel_ids::CHANGES,
            [true, false],
        ),
    ] {
        let (_store, view, cx) = open_repo_window(cx);
        let move_to = |target| DockCommand::MoveSection {
            section: SectionId::from(section),
            panel: panel(target),
        };
        run(&view, cx, move_to(host));
        run(&view, cx, DockCommand::PopOut(panel(host)));
        let popped = cx.update(|_window, app| view.read(app).dock_popped_out[&panel(host)].window);
        let mut popped = gpui::VisualTestContext::from_window(popped, &cx.cx);
        assert_eq!(drawn(&mut popped), [true, true], "{section} in {host}");

        run(&view, cx, move_to(home));
        assert_eq!(drawn(&mut popped), without, "{section} back in {home}");
        run(&view, cx, move_to(host));
        assert_eq!(
            drawn(&mut popped),
            [true, true],
            "{section} in {host} again"
        );
    }
}

const SESSION_FILE_ENV: &str = "GITCOMET_SESSION_FILE";

/// Applying a saved layout reads the file again, so one that could not be
/// written there is not saved. Runs in a subprocess with a session file of
/// its own.
#[test]
fn a_layouts_file_that_cannot_be_written_is_reported() {
    if std::env::var_os(SESSION_FILE_ENV).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // A folder in its place can be neither read nor replaced.
    std::fs::create_dir(dir.path().join("layouts.json")).unwrap();
    let output = gitcomet_core::process::background_command(std::env::current_exe().unwrap())
        .args(["unwritable_layouts_file_subprocess", "--nocapture"])
        .env(SESSION_FILE_ENV, dir.path().join("session.json"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "subtest failed:\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[gpui::test]
fn unwritable_layouts_file_subprocess(cx: &mut gpui::TestAppContext) {
    if std::env::var_os(SESSION_FILE_ENV).is_none() {
        return;
    }
    let (_store, view, cx) = open_repo_window(cx);
    for (command, expected) in [
        (DockCommand::SaveLayout, "Could not save the layout: "),
        (
            DockCommand::DeleteSaved(1),
            "Could not delete the saved layout Layout 1: ",
        ),
    ] {
        cx.update(|window, app| {
            crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::live(), || {
                view.update(app, |view, cx| {
                    view.run_dock_command(command, Some(window), cx)
                })
            })
        });
        cx.update(|_window, app| {
            let view = view.read(app);
            let toasts = view.toast_host.read(app).toasts_for_tests(app);
            let (kind, message) = toasts.last().expect("a notice");
            assert_eq!(*kind, components::ToastKind::Error);
            assert!(message.starts_with(expected), "{message}");
            assert!(view.named_layouts.slot(1).is_none());
        });
    }
}

/// A tab strip draws only its shown panel. The pane of a hidden tab keeps
/// its scroll, filter and selection, so it must not be made anew.
#[gpui::test]
fn a_moved_panels_pane_survives_switching_tabs(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = open_repo_window(cx);
    assert!(dock_pane_ids(&view, cx).is_empty(), "the factory layout");
    run(
        &view,
        cx,
        DockCommand::MovePanel {
            panel: panel(panel_ids::FILES),
            side: DockSide::Right,
            half: DockHalf::Primary,
        },
    );
    let panes = dock_pane_ids(&view, cx);
    assert_eq!(panes.len(), 1, "Files got a pane of its own");

    run(&view, cx, DockCommand::ShowPanel(panel(panel_ids::CHANGES)));
    assert_eq!(dock_pane_ids(&view, cx), panes);
    run(&view, cx, DockCommand::ShowPanel(panel(panel_ids::FILES)));
    assert_eq!(dock_pane_ids(&view, cx), panes, "the same pane shows again");

    // Putting Files back where it was drops the pane.
    run(
        &view,
        cx,
        DockCommand::RestorePanel(panel(panel_ids::FILES)),
    );
    assert!(dock_pane_ids(&view, cx).is_empty());
}

/// The store keeps one data request per repository and reloads only what it
/// asks for. A pane showing only Files must not replace the branch list's.
#[gpui::test]
fn moving_files_keeps_the_branch_lists_data_requested(cx: &mut gpui::TestAppContext) {
    let (store, view, cx) = open_repo_window(cx);
    test_support::drain_store_worker(&view, cx);
    let request = store.snapshot().repos[0].sidebar_data_request;
    assert!(
        request.stashes && request.submodules,
        "the open sidebar asks for every section: {request:?}"
    );

    run(
        &view,
        cx,
        DockCommand::MovePanel {
            panel: panel(panel_ids::FILES),
            side: DockSide::Right,
            half: DockHalf::Primary,
        },
    );
    assert_eq!(dock_pane_ids(&view, cx).len(), 1);
    test_support::drain_store_worker(&view, cx);
    let request = store.snapshot().repos[0].sidebar_data_request;
    assert!(
        request.stashes && request.submodules,
        "Branches still needs its sections: {request:?}"
    );
}

/// Every section header opens a menu of its own on right-click; each of
/// those leads on to the layout menu.
#[gpui::test]
fn a_section_headers_own_menu_leads_to_its_layout_menu(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = open_repo_window(cx);
    let repo_id = RepoId(1);
    let host = cx.update(|_window, app| view.read(app).popover_host.clone());
    let menus = [
        (
            PopoverKind::BranchSectionMenu {
                repo_id,
                section: BranchSection::Local,
            },
            section_ids::LOCAL_BRANCHES,
        ),
        (
            PopoverKind::BranchSectionMenu {
                repo_id,
                section: BranchSection::Remote,
            },
            section_ids::REMOTE_BRANCHES,
        ),
        (
            PopoverKind::worktree(repo_id, WorktreePopoverKind::SectionMenu),
            section_ids::WORKTREES,
        ),
        (
            PopoverKind::submodule(repo_id, SubmodulePopoverKind::SectionMenu),
            section_ids::SUBMODULES,
        ),
        (
            PopoverKind::annex(repo_id, AnnexPopoverKind::SectionMenu),
            section_ids::ANNEX,
        ),
        (
            PopoverKind::StashSectionMenu { repo_id },
            section_ids::STASHES,
        ),
        (PopoverKind::TagSectionMenu { repo_id }, section_ids::TAGS),
    ];
    for (kind, section) in menus {
        let actions = cx.update(|_window, app| {
            host.update(app, |host, cx| {
                host.context_menu_actions_for_test(&kind, cx)
            })
        });
        assert!(
            actions.iter().any(|action| matches!(
                action,
                ContextMenuAction::OpenDockMenu(DockMenuTarget::Section(id))
                    if id.as_str() == section
            )),
            "{section}'s header menu offers its layout menu"
        );
    }

    // Choosing it swaps the header's menu for the layout menu.
    let kind = PopoverKind::worktree(repo_id, WorktreePopoverKind::SectionMenu);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_at(kind.clone(), gpui::point(px(120.0), px(120.0)), window, cx)
        })
    });
    test_support::redraw(cx);
    let layout = cx
        .update(|_window, app| {
            host.update(app, |host, cx| {
                host.context_menu_actions_for_test(&kind, cx)
            })
        })
        .into_iter()
        .find(|action| matches!(action, ContextMenuAction::OpenDockMenu(_)))
        .unwrap();
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            host.context_menu_activate_action(layout, window, cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    match cx.update(|_window, app| test_support::popover_kind(view.read(app), app)) {
        Some(PopoverKind::DockMenu(menu)) => assert!(
            menu.entries
                .contains(&DockMenuEntry::Header("Worktrees".into())),
            "the worktrees section's layout menu: {menu:?}"
        ),
        other => panic!("expected the layout menu, got {other:?}"),
    }
}
