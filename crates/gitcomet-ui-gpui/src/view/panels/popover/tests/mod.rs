pub(super) use super::*;
pub(super) use gitcomet_core::error::{Error, ErrorKind};
pub(super) use gitcomet_core::services::{GitBackend, GitRepository, Result};
use gitcomet_ui_kit::test_support::VisualTestContext;
pub(super) use std::path::Path;
pub(super) use std::sync::Arc;
pub(super) use std::time::SystemTime;

fn drain_and_sync_store(view: &gpui::Entity<GitCometView>, cx: &mut VisualTestContext) {
    crate::view::test_support::drain_store_worker(view, cx);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            crate::view::test_support::sync_store_snapshot(view, cx)
        })
    });
    cx.run_until_parked();
}

pub(super) fn assert_window_focus(
    window: &gpui::Window,
    app: &gpui::App,
    expected: FocusHandle,
    message: &str,
) {
    assert_eq!(window.focused(app), Some(expected), "{message}");
}

pub(super) fn simulate_key_press(cx: &mut VisualTestContext, key: &str) {
    let keystroke = gitcomet_ui_kit::modifiers::parse_keystroke(key)
        .unwrap_or_else(|err| panic!("failed to parse test keystroke `{key}`: {err}"))
        .with_simulated_ime();

    cx.update(|window, app| {
        let _ = window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            app,
        );
        let _ = window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
            app,
        );
    });
    cx.run_until_parked();
}

/// Both checkout pickers fall back to their create row on typed Enter.
fn check_filtered_row_menu_enter(
    selector: &'static str,
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
) {
    use crate::view::test_support::redraw;

    cx.simulate_input("badg");
    redraw(cx);
    let at = cx
        .debug_bounds(selector)
        .expect("filtered checkout")
        .center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    redraw(cx);
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    let highlighted = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            host.update(app, |host, _| {
                assert!(
                    host.picker_row_menu.is_some(),
                    "the row menu must still own Enter"
                );
                *host.open_picker_selected_index().unwrap()
            })
        })
    };
    assert_eq!(highlighted(cx), None);
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(highlighted(cx), None);
    simulate_key_press(cx, "down");
    redraw(cx);
    assert_eq!(highlighted(cx), Some(0));
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert!(cx.update(|_, app| host.read(app).picker_row_menu.is_none()));
}

pub(super) use crate::view::test_support::TestBackend;

mod abort_wait;
mod add_repo_menu;
mod app_menu;
mod author_filter;
mod bare_mode;
mod branch;
mod browse_history;
mod cherry_pick;
mod clone;
mod commit;
mod commit_messages;
mod context_shortcuts;
mod deferred_requests;
mod dialog;
mod export;
mod external_diff;
mod file_actions;
mod file_history_file_picker;
mod focus;
mod git_flow;
mod git_flow_finish;
mod git_flow_undo;
mod git_flow_update;
mod interaction;
mod layout;
mod menu_models;
mod menu_placement;
mod mergetool_settings;
mod navigation;
mod picker;
mod refs;
mod remote_branch_picker;
mod repository_switcher;
mod section_menus;
mod sidebar_details;
mod stash;
mod status;
mod submenus;
mod submodule;
mod worktree;
mod worktree_badge;

mod appearance_and_refs;
